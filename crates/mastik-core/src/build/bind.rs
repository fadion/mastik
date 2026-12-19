//! Binding a layer's fields to variables: the bind and detach builders per field,
//! the commit-time passes that keep a binding through an edit, and which size
//! axes a layer authors.

use crate::document::Document;
use crate::id::NodeId;
use crate::node::{Node, NodeKind, Stroke};
use crate::op::{GeometryPatch, Operation, Transaction};
use crate::resolve::Resolved;
use kurbo::RoundedRectRadii;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    OPACITY_AGREEMENT, PaintTarget, bind_brush_at_all, detach_brush_at_all, stretched_across,
};

// --- binding a field to a variable --------------------------------------------

/// A field of a layer a variable can bind, with the place within it: which fill,
/// corner, gap or padding side, axis, type number, limit, stroke or effect number.
/// Each answers to its own bind and detach builder; [`bind_field_ops`] is the one
/// door over them.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundField {
    /// A fill's colour, by its index in the list, 0 the bottom.
    Fill(usize),
    /// A stroke's colour, by its index.
    Stroke(usize),
    /// A rectangle's or frame's four corners together.
    Radius,
    /// One corner: 0 top-left, 1 top-right, 2 bottom-right, 3 bottom-left. Any
    /// corner of a polygon or star is its one radius.
    Corner(usize),
    /// A container's gaps and padding: bit `k` is `SpacingVars` place `k` —
    /// column gap, row gap, padding top, right, bottom, left.
    Spacing(u8),
    Visible,
    /// Width (0) or height (1).
    Size(usize),
    Content,
    Family,
    /// A text's type number by its `TextVars` place: size, weight, line height,
    /// letter spacing, paragraph spacing.
    Type(usize),
    /// A layout item's limit by its `LimitVars` place: min width, max width, min
    /// height, max height.
    Limit(usize),
    Opacity,
    /// A stroke's width, by the stroke's item id.
    StrokeWidth(crate::ItemId),
    /// An effect's number, by the effect's item id and its `EffectVars` place: X,
    /// Y, blur, spread.
    Effect(crate::ItemId, usize),
    /// A flex container's direction (0) or wrap (1).
    Flow(usize),
}

impl BoundField {
    /// Whether the place it names exists, so no builder indexes past an array.
    pub fn in_range(self) -> bool {
        use crate::variable::{TEXT_CONTENT, TEXT_FAMILY};
        match self {
            BoundField::Corner(k) | BoundField::Limit(k) | BoundField::Effect(_, k) => k < 4,
            BoundField::Spacing(bits) => bits != 0 && bits < 1 << 6,
            BoundField::Size(k) | BoundField::Flow(k) => k < 2,
            BoundField::Type(k) => k < 7 && k != TEXT_CONTENT && k != TEXT_FAMILY,
            _ => true,
        }
    }

    /// The kind of variable the field binds, as `variable::check` asks it.
    pub fn kind(self) -> crate::variable::VarKind {
        use crate::variable::VarKind;
        match self {
            BoundField::Fill(_) | BoundField::Stroke(_) => VarKind::Color,
            BoundField::Visible => VarKind::Boolean,
            BoundField::Content | BoundField::Family | BoundField::Flow(_) => VarKind::String,
            BoundField::Type(k) => crate::variable::text_slot_kind(k),
            _ => VarKind::Number,
        }
    }
}

/// Bind `field` of every layer of `ids` to `var`, or detach it to the value it
/// draws for `None`. Nothing for a field whose place does not exist
/// ([`BoundField::in_range`]).
pub fn bind_field_ops(
    doc: &Document,
    ids: &[NodeId],
    field: BoundField,
    var: Option<crate::VarId>,
) -> Transaction {
    use crate::variable::{TEXT_CONTENT, TEXT_FAMILY};
    if !field.in_range() {
        return Transaction::default();
    }
    let paint = |target, index| match var {
        Some(v) => bind_brush_at_all(doc, ids, target, index, v),
        None => detach_brush_at_all(doc, ids, target, index),
    };
    match field {
        BoundField::Fill(i) => return paint(PaintTarget::Fill, i),
        BoundField::Stroke(i) => return paint(PaintTarget::Stroke, i),
        _ => {}
    }
    let text = |k: usize, id: NodeId| match var {
        Some(v) => {
            let mut vars = crate::TextVars::default();
            vars[k] = Some(v);
            bind_text_ops(doc, id, vars)
        }
        None => detach_text_ops(doc, id, std::array::from_fn(|j| j == k)),
    };
    let one = |id: NodeId| -> Vec<Operation> {
        // A polygon or star draws one radius, so any corner of it is that radius.
        let field = match (field, doc.get(id).map(|n| n.kind().has_four_corners())) {
            (BoundField::Corner(_), Some(false)) => BoundField::Radius,
            _ => field,
        };
        match (field, var) {
            (BoundField::Radius, Some(v)) => bind_corners_ops(doc, id, [Some(v); 4]),
            (BoundField::Radius, None) => detach_corners_ops(doc, id),
            (BoundField::Corner(k), Some(v)) => {
                let mut vars = [None; 4];
                vars[k] = Some(v);
                bind_corners_ops(doc, id, vars)
            }
            (BoundField::Corner(k), None) => detach_corner_ops(doc, id, k),
            (BoundField::Spacing(bits), v) => {
                let which: [bool; 6] = std::array::from_fn(|k| bits & (1 << k) != 0);
                match v {
                    Some(v) => bind_spacing_ops(doc, id, which.map(|on| on.then_some(v))),
                    None => detach_spacing_ops(doc, id, which),
                }
            }
            (BoundField::Visible, Some(v)) => bind_visible_ops(doc, id, v),
            (BoundField::Visible, None) => detach_visible_ops(doc, id),
            (BoundField::Size(k), Some(v)) => {
                let mut vars = [None; 2];
                vars[k] = Some(v);
                bind_size_ops(doc, id, vars)
            }
            (BoundField::Size(k), None) => {
                detach_size_ops(doc, id, std::array::from_fn(|j| j == k))
            }
            (BoundField::Content, _) => text(TEXT_CONTENT, id),
            (BoundField::Family, _) => text(TEXT_FAMILY, id),
            (BoundField::Type(k), _) => text(k, id),
            (BoundField::Limit(k), Some(v)) => bind_limit_ops(doc, id, k, v),
            (BoundField::Limit(k), None) => detach_limit_ops(doc, id, k),
            (BoundField::Opacity, Some(v)) => bind_opacity_ops(doc, id, v),
            (BoundField::Opacity, None) => detach_opacity_ops(doc, id),
            (BoundField::StrokeWidth(item), Some(v)) => bind_stroke_width_ops(doc, id, item, v),
            (BoundField::StrokeWidth(item), None) => detach_stroke_width_ops(doc, id, item),
            (BoundField::Effect(item, k), Some(v)) => bind_effect_ops(doc, id, item, k, v),
            (BoundField::Effect(item, k), None) => detach_effect_ops(doc, id, item, k),
            (BoundField::Flow(k), v) => bind_flow_ops(doc, id, k, v),
            (BoundField::Fill(_) | BoundField::Stroke(_), _) => Vec::new(),
        }
    };
    Transaction(ids.iter().flat_map(|id| one(*id)).collect())
}

/// Bind `id`'s corners to `vars` — `None` leaving a corner as it is. The bound
/// corners' literals are written 0, so a layer compares equal to its instance's
/// copy bound to the same variable (§5.3d). A polygon's or star's one radius is
/// bound as a rect's uniform one is, the same variable in all four slots. Empty
/// when `id` has no corner radius (`NodeKind::corner_radii`) or nothing would
/// change.
pub fn bind_corners_ops(doc: &Document, id: NodeId, vars: crate::CornerVars) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(corner_radii) = &node.kind().corner_radii() else {
        return Vec::new();
    };
    let mut next = node.corner_vars();
    for (k, v) in vars.iter().enumerate() {
        if v.is_some() {
            next[k] = *v;
        }
    }
    let zero = |k: usize, lit: f64| if next[k].is_some() { 0.0 } else { lit };
    let radii = RoundedRectRadii {
        top_left: zero(0, corner_radii.top_left),
        top_right: zero(1, corner_radii.top_right),
        bottom_right: zero(2, corner_radii.bottom_right),
        bottom_left: zero(3, corner_radii.bottom_left),
    };
    let mut ops = Vec::new();
    if radii != *corner_radii {
        ops.push(Operation::SetGeometry {
            id,
            geometry: GeometryPatch::CornerRadii(radii),
        });
    }
    if next != node.corner_vars() {
        ops.push(Operation::SetCornerVars { id, vars: next });
    }
    ops
}

/// Detach `id`'s bound corners to the radii they draw. Empty when no
/// corner is bound. Any write of a radius to a bound corner must carry this, or it
/// lands on a literal nobody draws.
pub fn detach_corners_ops(doc: &Document, id: NodeId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(corner_radii) = &node.kind().corner_radii() else {
        return Vec::new();
    };
    let Some(drawn) = doc.resolve_corners(id, *corner_radii) else {
        return Vec::new();
    };
    vec![
        Operation::SetGeometry {
            id,
            geometry: GeometryPatch::CornerRadii(drawn),
        },
        Operation::SetCornerVars {
            id,
            vars: Default::default(),
        },
    ]
}

/// [`detach_corners_ops`] for the one corner at `slot` of a `CornerVars` (TL, TR,
/// BR, BL), the other three as they are. Empty when that corner is not bound.
pub fn detach_corner_ops(doc: &Document, id: NodeId, slot: usize) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(corner_radii) = &node.kind().corner_radii() else {
        return Vec::new();
    };
    let mut vars = node.corner_vars();
    if vars.get(slot).copied().flatten().is_none() {
        return Vec::new();
    }
    let Some(drawn) = doc.resolve_corners(id, *corner_radii) else {
        return Vec::new();
    };
    vars[slot] = None;
    let mut radii = *corner_radii;
    match slot {
        0 => radii.top_left = drawn.top_left,
        1 => radii.top_right = drawn.top_right,
        2 => radii.bottom_right = drawn.bottom_right,
        _ => radii.bottom_left = drawn.bottom_left,
    }
    vec![
        Operation::SetGeometry {
            id,
            geometry: GeometryPatch::CornerRadii(radii),
        },
        Operation::SetCornerVars { id, vars },
    ]
}

/// The corner bindings `id` keeps when its radii are written `written`
/// (TL, TR, BR, BL) — [`keep_corner_bindings`]' judgement, corner by corner; any
/// corner not kept comes back `None`. Shared with the preview (`absorb`'s
/// `SetGeometry` arm), so a kept corner is not drawn square until the commit.
pub fn kept_corner_vars(doc: &Document, id: NodeId, written: [f64; 4]) -> crate::CornerVars {
    let Some(node) = doc.get(id) else {
        return Default::default();
    };
    let Some(corner_radii) = &node.kind().corner_radii() else {
        return Default::default();
    };
    let bound = node.corner_vars();
    let drawn = doc
        .resolve_corners(id, *corner_radii)
        .unwrap_or(*corner_radii);
    let drawn = [
        drawn.top_left,
        drawn.top_right,
        drawn.bottom_right,
        drawn.bottom_left,
    ];
    let literal = [
        corner_radii.top_left,
        corner_radii.top_right,
        corner_radii.bottom_right,
        corner_radii.bottom_left,
    ];
    std::array::from_fn(|k| bound[k].filter(|_| written[k] == drawn[k] || written[k] == literal[k]))
}

/// A radius written over a bound corner detaches it: the commit-time half of the
/// binding, so no writer of a radius has to know about bindings. It adds the
/// `SetCornerVars` that lets the written value be drawn.
///
/// This is the rule the other `keep_*_bindings` follow. A bound value written what
/// it draws stays bound, its literal put back in the patch (the fields read values
/// as drawn, so a per-corner edit hands back all four); any other value detaches.
/// A value written its own literal stays bound too, since some writers build from
/// the stored kind (the Scale tool's `0 × s`, a per-corner ↺); the price is that a
/// 0 typed over a bound value detaches nothing, and the chip's retype is its door.
/// A transaction that sets the binding itself is left alone.
pub fn keep_corner_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    let sets_vars: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetCornerVars { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let mut detached: FxHashMap<NodeId, crate::CornerVars> = FxHashMap::default();
    for op in tx.0.iter_mut() {
        let Operation::SetGeometry { id, geometry } = op else {
            continue;
        };
        if sets_vars.contains(id) {
            continue;
        }
        let Some(node) = doc.get(*id) else { continue };
        let Some(corner_radii) = &node.kind().corner_radii() else {
            continue;
        };
        let bound = node.corner_vars();
        if bound.iter().all(Option::is_none) {
            continue;
        }
        let mut written = match geometry {
            GeometryPatch::CornerRadius(r) => [*r; 4],
            GeometryPatch::CornerRadii(r) => {
                [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
            }
            _ => continue,
        };
        let literal = [
            corner_radii.top_left,
            corner_radii.top_right,
            corner_radii.bottom_right,
            corner_radii.bottom_left,
        ];
        let kept = kept_corner_vars(doc, *id, written);
        let vars = detached.entry(*id).or_insert(bound);
        for k in 0..4 {
            if vars[k].is_none() {
                continue;
            }
            if kept[k].is_some() {
                written[k] = literal[k];
            } else {
                vars[k] = None;
            }
        }
        *geometry = GeometryPatch::CornerRadii(RoundedRectRadii {
            top_left: written[0],
            top_right: written[1],
            bottom_right: written[2],
            bottom_left: written[3],
        });
    }
    let mut ids: Vec<NodeId> = detached.keys().copied().collect();
    ids.sort();
    for id in ids {
        let vars = detached[&id];
        if doc.get(id).is_some_and(|n| n.corner_vars() != vars) {
            tx.0.push(Operation::SetCornerVars { id, vars });
        }
    }
    tx
}

/// Bind container `id`'s gaps and padding to `vars` — `None` leaving a slot as
/// it is, [`bind_corners_ops`]' shape: the bound slots' literals are written 0.
/// Empty when `id` has no layout or nothing would change.
pub fn bind_spacing_ops(doc: &Document, id: NodeId, vars: crate::SpacingVars) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(display) = node.display() else {
        return Vec::new();
    };
    let mut next = node.spacing_vars();
    for (k, v) in vars.iter().enumerate() {
        if v.is_some() {
            next[k] = *v;
        }
    }
    let mut s = display.spacing();
    for k in 0..6 {
        if next[k].is_some() {
            s[k] = 0.0;
        }
    }
    let mut ops = Vec::new();
    if s != display.spacing() {
        let mut d = display.clone();
        d.set_spacing(s);
        ops.push(Operation::SetDisplay {
            id,
            display: Some(d),
        });
    }
    if next != node.spacing_vars() {
        ops.push(Operation::SetSpacingVars { id, vars: next });
    }
    ops
}

/// Detach the slots of container `id` that `which` names to the numbers they
/// lay out at, the other slots as they are. Empty when none of them is bound.
pub fn detach_spacing_ops(doc: &Document, id: NodeId, which: [bool; 6]) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(display) = node.display() else {
        return Vec::new();
    };
    let mut vars = node.spacing_vars();
    if !(0..6).any(|k| which[k] && vars[k].is_some()) {
        return Vec::new();
    }
    let drawn = doc
        .spacing_drawn_in(doc.variables(), id, display, vars)
        .spacing();
    let mut s = display.spacing();
    for k in 0..6 {
        if which[k] && vars[k].is_some() {
            s[k] = drawn[k];
            vars[k] = None;
        }
    }
    let mut d = display.clone();
    d.set_spacing(s);
    vec![
        Operation::SetDisplay {
            id,
            display: Some(d),
        },
        Operation::SetSpacingVars { id, vars },
    ]
}

/// The bindings container `id` keeps when its layout is written `written` —
/// [`keep_spacing_bindings`]' judgement, slot by slot; any slot not kept comes
/// back `None`. Shared with the preview (`absorb`'s `SetDisplay` arm), so a scrub
/// draws the slot where the commit will put it.
pub fn kept_spacing_vars(
    doc: &Document,
    id: NodeId,
    written: &crate::container::Display,
) -> crate::SpacingVars {
    let Some(node) = doc.get(id) else {
        return Default::default();
    };
    let bound = node.spacing_vars();
    let Some(was) = node.display() else {
        return Default::default();
    };
    let literal = was.spacing();
    let drawn = doc
        .spacing_drawn_in(doc.variables(), id, was, bound)
        .spacing();
    let w = written.spacing();
    std::array::from_fn(|k| bound[k].filter(|_| w[k] == drawn[k] || w[k] == literal[k]))
}

/// Keeps every layer holding an aspect ratio at it, so its stored size — what a
/// layer no layout sizes is drawn by, and what a layout measures a shape by — is
/// always the ratio's:
///
/// - a resize changing the driving side (or both) sets the derived side from it;
///   one changing only the derived side — a drag on its handle — sets the
///   driving side from that instead, the derived side being the ratio's;
/// - a ratio set or changed with no resize beside it resizes the derived side;
/// - binding either size axis to a variable takes the ratio off, and a layer
///   with a bound axis is left alone.
///
/// Patches the transaction's own `SetGeometry` in place, so the gesture preview
/// can run it on the resize it draws.
///
/// Which side an edit changed is judged against the stored size and, given
/// `res`, the drawn one: tools write the size a layer is drawn at, which a
/// stretch or an inset makes differ from the stored one.
pub fn keep_ratios(doc: &Document, res: Option<&Resolved>, mut tx: Transaction) -> Transaction {
    use crate::container::{AspectRatio, RatioSide, holds_ratio};
    // **A ratio and a size binding do not mix**: a bound axis's stored literal is
    // 0, which a ratio would read as a size. Binding either axis takes the ratio
    // off in the same step, and a layer with a bound axis is left alone.
    let mut bound: Vec<(NodeId, bool)> = Vec::new();
    for op in &tx.0 {
        if let Operation::SetSizeVars { id, vars } = op {
            let any = vars.iter().any(Option::is_some);
            match bound.iter_mut().find(|(n, _)| n == id) {
                Some((_, b)) => *b = any,
                None => bound.push((*id, any)),
            }
        }
    }
    let is_bound = |id: NodeId| match bound.iter().find(|(n, _)| *n == id) {
        Some((_, b)) => *b,
        None => doc
            .get(id)
            .is_some_and(|n| n.size_vars().iter().any(Option::is_some)),
    };
    for &(id, binds) in &bound {
        if !binds {
            continue;
        }
        let mut patched = false;
        for op in tx.0.iter_mut() {
            if let Operation::SetLayoutItem { id: i, item } = op
                && *i == id
            {
                item.aspect_ratio = None;
                patched = true;
            }
        }
        if !patched
            && let Some(item) = doc.get(id).map(|n| *n.item())
            && item.aspect_ratio.is_some()
        {
            tx.0.push(Operation::SetLayoutItem {
                id,
                item: crate::container::LayoutItem {
                    aspect_ratio: None,
                    ..item
                },
            });
        }
    }
    // Each touched layer's ratio as the transaction leaves it.
    let mut ratios: Vec<(NodeId, Option<AspectRatio>, bool)> = Vec::new();
    for op in &tx.0 {
        let (id, set) = match op {
            Operation::SetLayoutItem { id, item } => (*id, Some(item.aspect_ratio)),
            Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Size(_),
            } => (*id, None),
            _ => continue,
        };
        let was = doc.get(id).and_then(|n| n.item().aspect_ratio);
        match ratios.iter_mut().find(|(n, ..)| *n == id) {
            Some((_, r, changed)) => {
                if let Some(s) = set {
                    *r = s;
                    *changed = s != was;
                }
            }
            None => ratios.push((id, set.unwrap_or(was), set.is_some_and(|s| s != was))),
        }
    }
    let mut resized: FxHashSet<NodeId> = FxHashSet::default();
    for op in tx.0.iter_mut() {
        let Operation::SetGeometry {
            id,
            geometry: GeometryPatch::Size(new),
        } = op
        else {
            continue;
        };
        resized.insert(*id);
        let Some(r) = ratios
            .iter()
            .find(|(n, ..)| n == id)
            .and_then(|(_, r, _)| *r)
            .filter(|r| r.is_valid())
        else {
            continue;
        };
        let Some(old) = doc
            .get(*id)
            .filter(|n| holds_ratio(n.kind()) && !is_bound(*id))
            .and_then(|n| crate::edit::resizable_size(n.kind()))
        else {
            continue;
        };
        let drawn = res
            .and_then(|r| r.used_kind(doc, *id))
            .and_then(crate::edit::resizable_size)
            .unwrap_or(old);
        // Only the derived side changed, against the stored size or the drawn:
        // `height` says the derived side is the height.
        let only = |height: bool| {
            [old, drawn].iter().any(|was| match height {
                true => new.width == was.width && new.height != was.height,
                false => new.height == was.height && new.width != was.width,
            })
        };
        *new = match r.side {
            RatioSide::Height if only(true) => kurbo::Size::new(new.height * r.ratio, new.height),
            RatioSide::Width if only(false) => kurbo::Size::new(new.width, new.width / r.ratio),
            _ => r.applied(*new),
        };
    }
    for (id, r, changed) in ratios {
        let Some(r) = r.filter(|r| changed && r.is_valid() && !resized.contains(&id)) else {
            continue;
        };
        let Some(old) = doc
            .get(id)
            .filter(|n| holds_ratio(n.kind()) && !is_bound(id))
            .and_then(|n| crate::edit::resizable_size(n.kind()))
        else {
            continue;
        };
        let to = r.applied(old);
        if to != old {
            tx.0.push(Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Size(to),
            });
        }
    }
    tx
}

/// Keeps the items of every grid whose areas `tx` changes naming areas it has:
/// an item naming an area that is gone takes the name of a new area on the same
/// cells (a rename), or none and goes back to its own lines (a removal) — in
/// the same step, whichever door changed the areas.
///
/// The edit's own `SetLayoutItem` for such an item is patched where it stands;
/// otherwise one is appended.
pub fn keep_area_names(doc: &Document, mut tx: Transaction) -> Transaction {
    use crate::container::{AreaName, Display};
    // Each grid's areas as the transaction leaves them.
    let mut changed: Vec<(NodeId, FxHashMap<AreaName, Option<AreaName>>)> = Vec::new();
    // In the order the grids are first written, so the appended ops are too.
    let mut last: Vec<(NodeId, Vec<crate::container::GridArea>)> = Vec::new();
    for op in &tx.0 {
        if let Operation::SetDisplay {
            id,
            display: Some(Display::Grid(g)),
        } = op
        {
            match last.iter_mut().find(|(n, _)| n == id) {
                Some((_, a)) => a.clone_from(&g.areas),
                None => last.push((*id, g.areas.clone())),
            }
        }
    }
    for (id, now) in last {
        let Some(Display::Grid(was)) = doc.get(id).and_then(|n| n.display()) else {
            continue;
        };
        if was.areas == now {
            continue;
        }
        let renamed: FxHashMap<AreaName, Option<AreaName>> = was
            .areas
            .iter()
            .filter(|a| !now.iter().any(|n| n.name == a.name))
            .map(|a| {
                let to = now
                    .iter()
                    .find(|n| {
                        n.columns == a.columns
                            && n.rows == a.rows
                            && !was.areas.iter().any(|w| w.name == n.name)
                    })
                    .map(|n| n.name);
                (a.name, to)
            })
            .collect();
        if !renamed.is_empty() {
            changed.push((id, renamed));
        }
    }
    for (id, renamed) in changed {
        let Some(node) = doc.get(id) else { continue };
        for &child in node.children() {
            let follow = |item: &mut crate::container::LayoutItem| {
                if let Some(to) = item.grid_area.and_then(|n| renamed.get(&n)) {
                    item.grid_area = *to;
                }
            };
            let mut patched = false;
            for op in tx.0.iter_mut() {
                if let Operation::SetLayoutItem { id, item } = op
                    && *id == child
                {
                    follow(item);
                    patched = true;
                }
            }
            if patched {
                continue;
            }
            let Some(was) = doc.get(child).map(|c| *c.item()) else {
                continue;
            };
            let mut item = was;
            follow(&mut item);
            if item != was {
                tx.0.push(Operation::SetLayoutItem { id: child, item });
            }
        }
    }
    tx
}

/// [`keep_corner_bindings`]' rule for a container's gaps and padding, adding the
/// `SetSpacingVars`. Propagation runs after it (`propagate::owed`), so a copy
/// follows a detach through the main's `SetSpacingVars`. A layout taken away
/// (`SetDisplay` to `None`) clears every binding.
pub fn keep_spacing_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    let sets_vars: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetSpacingVars { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let mut detached: FxHashMap<NodeId, crate::SpacingVars> = FxHashMap::default();
    for op in tx.0.iter_mut() {
        let Operation::SetDisplay { id, display } = op else {
            continue;
        };
        if sets_vars.contains(id) {
            continue;
        }
        let Some(node) = doc.get(*id) else { continue };
        let bound = node.spacing_vars();
        if bound.iter().all(Option::is_none) {
            continue;
        }
        let vars = detached.entry(*id).or_insert(bound);
        let Some(display) = display.as_mut() else {
            *vars = Default::default();
            continue;
        };
        let kept = kept_spacing_vars(doc, *id, display);
        let literal = node.display().map_or([0.0; 6], |w| w.spacing());
        let mut written = display.spacing();
        for k in 0..6 {
            if vars[k].is_none() {
                continue;
            }
            if kept[k].is_some() {
                written[k] = literal[k];
            } else {
                vars[k] = None;
            }
        }
        display.set_spacing(written);
    }
    let mut ids: Vec<NodeId> = detached.keys().copied().collect();
    ids.sort();
    for id in ids {
        let vars = detached[&id];
        if doc.get(id).is_some_and(|n| n.spacing_vars() != vars) {
            tx.0.push(Operation::SetSpacingVars { id, vars });
        }
    }
    tx
}

/// `written`, container `id`'s new layout, with its direction's and wrap's
/// bindings where the commit leaves them — [`keep_flow_bindings`]' judgement,
/// shared with the preview. A binding the write keeps (the same variable as the
/// stored one) stays when the write states what it draws or its literal, the
/// literal put back; any other literal detaches it. A binding the write
/// changes or clears is left as written.
pub fn kept_flow(
    doc: &Document,
    id: NodeId,
    written: &crate::container::Display,
) -> crate::container::Display {
    use crate::container::Display;
    let mut out = written.clone();
    let (Some(node), Display::Flex(w)) = (doc.get(id), &mut out) else {
        return out;
    };
    let Some(Display::Flex(was)) = node.display() else {
        return out;
    };
    if was.direction_var.is_none() && was.wrap_var.is_none() {
        return out;
    }
    let drawn = match doc.spacing_drawn_in(doc.variables(), id, &Display::Flex(*was), [None; 6]) {
        Display::Flex(f) => f,
        _ => *was,
    };
    if w.direction_var.is_some() && w.direction_var == was.direction_var {
        if w.direction == drawn.direction || w.direction == was.direction {
            w.direction = was.direction;
        } else {
            w.direction_var = None;
        }
    }
    if w.wrap_var.is_some() && w.wrap_var == was.wrap_var {
        if w.wrap == drawn.wrap || w.wrap == was.wrap {
            w.wrap = was.wrap;
        } else {
            w.wrap_var = None;
        }
    }
    out
}

/// Whether `op` writes a string variable's value, or an alias that may reach
/// one — what can turn a bound flex direction or wrap in some mode.
fn writes_strings(op: &Operation) -> bool {
    use crate::variable::{Cell, VarKind};
    let stringy = |c: &Cell| matches!(c, Cell::String(_) | Cell::Alias(_));
    match op {
        Operation::SetVariableCell { cell, .. } => stringy(cell),
        Operation::SetVariable { var } => var.kind == VarKind::String,
        Operation::AddMode { cells, .. } => cells.iter().any(|(_, c)| stringy(c)),
        _ => false,
    }
}

/// The two-half rule for a flex direction's and wrap's bindings, which ride in
/// the layout: every `SetDisplay` rewritten by [`kept_flow`].
///
/// Then a binding to a string that names no direction or wrap in some mode
/// ([`crate::variable::names_one_everywhere`]) detaches to what it draws — judged on the
/// tree the transaction leaves, for every flex it writes or brings in, and every
/// bound one when it writes a cell. Rewritten in the transaction's last write of
/// that layout, else appended.
pub fn keep_flow_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    use crate::container::Display;
    use crate::variable::{self, Field};
    for op in tx.0.iter_mut() {
        if let Operation::SetDisplay {
            id,
            display: Some(display),
        } = op
        {
            *display = kept_flow(doc, *id, display);
        }
    }
    let bound = |n: &Node| matches!(n.display(), Some(Display::Flex(f)) if f.flow_vars().iter().any(Option::is_some));
    let mut judged: Vec<NodeId> = Vec::new();
    for op in &tx.0 {
        match op {
            Operation::SetDisplay {
                id,
                display: Some(Display::Flex(f)),
            } if f.flow_vars().iter().any(Option::is_some) => judged.push(*id),
            Operation::InsertSubtree { nodes, .. } => {
                judged.extend(nodes.iter().filter(|n| bound(n)).map(|n| n.id));
            }
            _ => {}
        }
    }
    if tx.0.iter().any(writes_strings) {
        judged.extend(doc.node_map().values().filter(|n| bound(n)).map(|n| n.id));
    }
    if judged.is_empty() {
        return tx;
    }
    judged.sort();
    judged.dedup();
    let mut after = doc.clone();
    // Unchecked: a link the commit's later passes cut fails `component::check` until then.
    if after.apply_unchecked(&tx).is_err() {
        return tx;
    }
    let t = after.variables();
    for id in judged {
        let Some(Display::Flex(mut f)) = after.get(id).and_then(Node::display).cloned() else {
            continue;
        };
        // What it drew before the edit, as a size binding detaches to: after a
        // cell edit the word may name nothing, and the literal is a placeholder.
        let drawn = match doc.resolved_display(id).as_deref() {
            Some(Display::Flex(d)) => *d,
            _ => match after.spacing_drawn_in(t, id, &Display::Flex(f), [None; 6]) {
                Display::Flex(d) => d,
                _ => f,
            },
        };
        let names = |v: Option<crate::VarId>, field| {
            v.is_none_or(|v| variable::names_one_everywhere(t, v, field))
        };
        if names(f.direction_var, Field::FlexDirection) && names(f.wrap_var, Field::FlexWrap) {
            continue;
        }
        if !names(f.direction_var, Field::FlexDirection) {
            f.direction = drawn.direction;
            f.direction_var = None;
        }
        if !names(f.wrap_var, Field::FlexWrap) {
            f.wrap = drawn.wrap;
            f.wrap_var = None;
        }
        let last = tx.0.iter_mut().rev().find_map(|op| match op {
            Operation::SetDisplay { id: n, display } if *n == id => Some(display),
            _ => None,
        });
        match last {
            Some(display) => *display = Some(Display::Flex(f)),
            None => tx.0.push(Operation::SetDisplay {
                id,
                display: Some(Display::Flex(f)),
            }),
        }
    }
    tx
}

/// Bind container `id`'s flex direction (`slot` 0) or wrap (`slot` 1) to
/// string variable `var`, or detach it with `None` to what it draws. Empty on a
/// layer with no flex layout, or when nothing would change.
pub fn bind_flow_ops(
    doc: &Document,
    id: NodeId,
    slot: usize,
    var: Option<crate::VarId>,
) -> Vec<Operation> {
    use crate::container::Display;
    let Some(Display::Flex(was)) = doc.get(id).and_then(Node::display) else {
        return Vec::new();
    };
    let Display::Flex(drawn) =
        doc.spacing_drawn_in(doc.variables(), id, &Display::Flex(*was), [None; 6])
    else {
        return Vec::new();
    };
    let mut f = *was;
    match slot {
        0 => {
            f.direction = drawn.direction;
            f.direction_var = var;
        }
        _ => {
            f.wrap = drawn.wrap;
            f.wrap_var = var;
        }
    }
    if f == *was {
        return Vec::new();
    }
    vec![Operation::SetDisplay {
        id,
        display: Some(Display::Flex(f)),
    }]
}

/// Bind layer `id`'s visibility to boolean variable `var`; the literal is written
/// true. Empty when nothing would change.
pub fn bind_visible_ops(doc: &Document, id: NodeId, var: crate::VarId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut ops = Vec::new();
    if !node.visible() {
        ops.push(Operation::SetVisible { id, visible: true });
    }
    if node.visible_var() != Some(var) {
        ops.push(Operation::SetVisibleVar { id, var: Some(var) });
    }
    ops
}

/// Detach layer `id`'s visibility to whether it is shown. Empty when not bound.
pub fn detach_visible_ops(doc: &Document, id: NodeId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    if node.visible_var().is_none() {
        return Vec::new();
    }
    vec![
        Operation::SetVisible {
            id,
            visible: doc.shown(id),
        },
        Operation::SetVisibleVar { id, var: None },
    ]
}

/// [`keep_corner_bindings`]' rule for `SetVisible`, with one half only: a write of
/// its own literal is not excused. The literal is the `true` [`bind_visible_ops`]
/// writes, and bringing a hidden bound layer back writes exactly that, so excusing
/// it would make the edit do nothing.
pub fn keep_visible_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    let sets_var: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetVisibleVar { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let mut detached: Vec<NodeId> = Vec::new();
    for op in tx.0.iter_mut() {
        let Operation::SetVisible { id, visible } = op else {
            continue;
        };
        if sets_var.contains(id) {
            continue;
        }
        let Some(node) = doc.get(*id) else { continue };
        if node.visible_var().is_none() {
            continue;
        }
        if *visible == doc.shown(*id) {
            *visible = node.visible();
        } else if !detached.contains(id) {
            detached.push(*id);
        }
    }
    detached.sort();
    for id in detached {
        tx.0.push(Operation::SetVisibleVar { id, var: None });
    }
    tx
}

/// Bind layer `id`'s opacity to number variable `var`, read as a percentage. The
/// literal is written 0, so a reader that skips [`Document::drawn_opacity`] draws
/// the layer invisible rather than nearly right. Empty when nothing would change.
pub fn bind_opacity_ops(doc: &Document, id: NodeId, var: crate::VarId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut ops = Vec::new();
    if node.opacity() != 0.0 {
        ops.push(Operation::SetOpacity { id, opacity: 0.0 });
    }
    if node.opacity_var() != Some(var) {
        ops.push(Operation::SetOpacityVar { id, var: Some(var) });
    }
    ops
}

/// Detach layer `id`'s opacity to what it draws. Empty when it is not bound.
pub fn detach_opacity_ops(doc: &Document, id: NodeId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    if node.opacity_var().is_none() {
        return Vec::new();
    }
    vec![
        Operation::SetOpacity {
            id,
            opacity: doc.drawn_opacity(id),
        },
        Operation::SetOpacityVar { id, var: None },
    ]
}

/// [`keep_visible_bindings`]' rule for `SetOpacity` (one half): the literal is the
/// 0 [`bind_opacity_ops`] writes, and 0% typed over a bound layer means make it
/// invisible, so excusing it would do nothing.
pub fn keep_opacity_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    let sets_var: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetOpacityVar { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let mut detached: Vec<NodeId> = Vec::new();
    for op in tx.0.iter_mut() {
        let Operation::SetOpacity { id, opacity } = op else {
            continue;
        };
        if sets_var.contains(id) {
            continue;
        }
        let Some(node) = doc.get(*id) else { continue };
        if node.opacity_var().is_none() {
            continue;
        }
        if (*opacity - doc.drawn_opacity(*id)).abs() < OPACITY_AGREEMENT {
            *opacity = node.opacity();
        } else if !detached.contains(id) {
            detached.push(*id);
        }
    }
    detached.sort();
    for id in detached {
        tx.0.push(Operation::SetOpacityVar { id, var: None });
    }
    tx
}

/// Bind stroke `item` of layer `id` to number variable `var`: its width written 0.
/// Empty when nothing would change, the layer has no such stroke, or the stroke
/// draws `Custom` sides ([`draws_own_sides`]), which draw none of `width`.
pub fn bind_stroke_width_ops(
    doc: &Document,
    id: NodeId,
    item: crate::ItemId,
    var: crate::VarId,
) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut strokes = node.paint().strokes.clone();
    let Some(s) = strokes.iter_mut().find(|s| s.id == item) else {
        return Vec::new();
    };
    if (s.width == 0.0 && s.width_var == Some(var)) || draws_own_sides(node.kind(), s) {
        return Vec::new();
    }
    s.width = 0.0;
    s.width_var = Some(var);
    vec![Operation::SetStrokes { id, strokes }]
}

/// Whether `stroke` on a layer of `kind` draws `Custom` sides — its own four
/// widths and none of `width`. Through [`crate::geometry::effective_sides`], so a
/// `Custom` stroke on an ellipse or path, drawn at `width`, binds like any other.
pub fn draws_own_sides(kind: &NodeKind, stroke: &Stroke) -> bool {
    matches!(
        crate::geometry::effective_sides(kind, stroke),
        crate::StrokeSides::Custom { .. }
    )
}

/// Detach stroke `item` of layer `id` to the width it draws. Empty when not bound.
pub fn detach_stroke_width_ops(doc: &Document, id: NodeId, item: crate::ItemId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut strokes = node.paint().strokes.clone();
    let Some(s) = strokes.iter_mut().find(|s| s.id == item) else {
        return Vec::new();
    };
    let Some(var) = s.width_var else {
        return Vec::new();
    };
    s.width = doc.stroke_width_drawn_in(doc.variables(), id, var);
    s.width_var = None;
    vec![Operation::SetStrokes { id, strokes }]
}

/// `strokes`, a list about to be written to layer `id`, with a bound width the
/// write leaves bound kept and any other detached: the commit's rule
/// ([`keep_stroke_width_bindings`]) and the preview's.
///
/// [`keep_corner_bindings`]' rule, both halves; the literal half is load-bearing
/// because every stroke-card edit rebuilds the whole list from the stored items. A
/// stroke whose binding the write changes is left alone, except one drawing its
/// own sides ([`draws_own_sides`]), which is detached at the width it drew.
pub fn kept_stroke_widths(
    doc: &Document,
    id: NodeId,
    mut strokes: Vec<crate::Keyed<Stroke>>,
) -> Vec<crate::Keyed<Stroke>> {
    let Some(node) = doc.get(id) else {
        return strokes;
    };
    for s in strokes.iter_mut() {
        let Some(var) = s.width_var else { continue };
        // Holds no width binding, whoever wrote it (e.g. a pasted `Custom` stroke).
        if draws_own_sides(node.kind(), s) {
            s.width = doc.stroke_width_drawn_in(doc.variables(), id, var);
            s.width_var = None;
            continue;
        }
        let Some(old) = node.paint().strokes.iter().find(|o| o.id == s.id) else {
            continue;
        };
        if old.width_var != Some(var) {
            continue;
        }
        let drawn = doc.stroke_width_drawn_in(doc.variables(), id, var);
        if s.width == old.width || (s.width - drawn).abs() < 1e-9 {
            s.width = old.width;
        } else {
            s.width_var = None;
        }
    }
    strokes
}

/// Bind number `slot` ([`crate::EffectVars`]' places) of effect `item` on layer
/// `id` to number variable `var`: its literal written 0. Empty when nothing would
/// change, the layer has no such effect, or its kind has no such number (a layer
/// blur's X, Y or spread; any filter's).
pub fn bind_effect_ops(
    doc: &Document,
    id: NodeId,
    item: crate::ItemId,
    slot: usize,
    var: crate::VarId,
) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut effects = node.effects().to_vec();
    let Some(e) = effects.iter_mut().find(|e| e.id == item) else {
        return Vec::new();
    };
    match e.numbers().get(slot).copied().flatten() {
        None => return Vec::new(),
        Some(x) if x == 0.0 && e.vars[slot] == Some(var) => return Vec::new(),
        Some(_) => {}
    }
    e.value.set_number(slot, 0.0);
    e.vars[slot] = Some(var);
    vec![Operation::SetEffects { id, effects }]
}

/// Detach number `slot` of effect `item` on layer `id` to what it draws. Empty
/// when it is not bound.
pub fn detach_effect_ops(
    doc: &Document,
    id: NodeId,
    item: crate::ItemId,
    slot: usize,
) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut effects = node.effects().to_vec();
    let Some(e) = effects.iter_mut().find(|e| e.id == item) else {
        return Vec::new();
    };
    let Some(var) = e.vars.get(slot).copied().flatten() else {
        return Vec::new();
    };
    let x = doc.effect_number_drawn_in(doc.variables(), id, var, slot);
    e.value.set_number(slot, x);
    e.vars[slot] = None;
    vec![Operation::SetEffects { id, effects }]
}

/// `effects`, an effect list about to be written to layer `id`, with each bound
/// number the write leaves bound kept and any other detached: the commit's rule
/// ([`keep_effect_bindings`]) and the preview's, [`kept_stroke_widths`]' shape.
///
/// [`keep_corner_bindings`]' rule, both halves; the literal half is load-bearing
/// because every effects-card edit rebuilds the whole list. A binding on a number
/// the effect's kind no longer has goes whoever wrote it.
pub fn kept_effect_vars(
    doc: &Document,
    id: NodeId,
    mut effects: Vec<crate::Keyed<crate::Effect>>,
) -> Vec<crate::Keyed<crate::Effect>> {
    let Some(node) = doc.get(id) else {
        return effects;
    };
    for e in effects.iter_mut() {
        let numbers = e.numbers();
        let old = node.effects().iter().find(|o| o.id == e.id);
        for (slot, number) in numbers.into_iter().enumerate() {
            let Some(var) = e.vars[slot] else { continue };
            let Some(x) = number else {
                e.vars[slot] = None;
                continue;
            };
            let Some(old) = old.filter(|o| o.vars[slot] == Some(var)) else {
                continue;
            };
            let literal = old.numbers()[slot];
            let drawn = doc.effect_number_drawn_in(doc.variables(), id, var, slot);
            if literal == Some(x) || (x - drawn).abs() < 1e-9 {
                e.value.set_number(slot, literal.unwrap_or(0.0));
            } else {
                e.vars[slot] = None;
            }
        }
    }
    effects
}

/// [`keep_corner_bindings`]' rule for every `SetEffects`, through [`kept_effect_vars`].
pub fn keep_effect_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    for op in tx.0.iter_mut() {
        if let Operation::SetEffects { id, effects } = op {
            *effects = kept_effect_vars(doc, *id, std::mem::take(effects));
        }
    }
    tx
}

/// Bind limit `k` of layer `id`'s layout item (`variable::LimitVars`' order) to
/// number variable `var`, its literal written `Px(0)`. Empty when it already is.
pub fn bind_limit_ops(doc: &Document, id: NodeId, k: usize, var: crate::VarId) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut item = *node.item();
    item.limit_vars[k] = Some(var);
    *item.limit_mut(k) = crate::container::Dimension::Px(0.0);
    if item == *node.item() {
        return Vec::new();
    }
    vec![Operation::SetLayoutItem { id, item }]
}

/// Detach limit `k` of layer `id` to the px it lays out at against table `t`.
/// Empty when it is not bound.
pub fn detach_limit_ops_in(
    doc: &Document,
    t: &crate::Variables,
    id: NodeId,
    k: usize,
) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    if node.item().limit_vars[k].is_none() {
        return Vec::new();
    }
    let drawn = doc.limits_drawn_in(t, id, *node.item()).limit(k);
    let mut item = *node.item();
    item.limit_vars[k] = None;
    *item.limit_mut(k) = drawn;
    vec![Operation::SetLayoutItem { id, item }]
}

/// [`detach_limit_ops_in`] against the document's own table.
pub fn detach_limit_ops(doc: &Document, id: NodeId, k: usize) -> Vec<Operation> {
    detach_limit_ops_in(doc, doc.variables(), id, k)
}

/// `item`, about to be written to layer `id`, with each bound limit the write
/// leaves bound kept and any other detached — [`keep_corner_bindings`]' two
/// halves: a write of the literal `Px(0)` or of the px drawn keeps it (every
/// item edit writes the whole record), any other value detaches. A binding the
/// write itself sets is left alone. Shared by the commit and the preview.
pub fn kept_limits(
    doc: &Document,
    id: NodeId,
    mut item: crate::container::LayoutItem,
) -> crate::container::LayoutItem {
    let Some(node) = doc.get(id) else {
        return item;
    };
    let was = *node.item();
    let drawn = doc.resolved_item(id);
    for k in 0..item.limit_vars.len() {
        let Some(var) = item.limit_vars[k] else {
            continue;
        };
        if was.limit_vars[k] != Some(var) {
            continue;
        }
        let written = item.limit(k);
        if written == was.limit(k) || written == drawn.limit(k) {
            *item.limit_mut(k) = was.limit(k);
        } else {
            item.limit_vars[k] = None;
        }
    }
    item
}

/// [`keep_corner_bindings`]' rule for every `SetLayoutItem`, through [`kept_limits`].
pub fn keep_limit_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    for op in tx.0.iter_mut() {
        if let Operation::SetLayoutItem { id, item } = op {
            *item = kept_limits(doc, *id, *item);
        }
    }
    tx
}

/// [`keep_corner_bindings`]' rule for every `SetStrokes`, through [`kept_stroke_widths`].
pub fn keep_stroke_width_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    for op in tx.0.iter_mut() {
        if let Operation::SetStrokes { id, strokes } = op {
            *strokes = kept_stroke_widths(doc, *id, std::mem::take(strokes));
        }
    }
    tx
}

/// Which of `id`'s width and height the user sets: the axes a number variable may
/// bind (only a hand-set size is bindable). `[false; 2]` for a kind with no stored
/// size ([`NodeKind::box_size`]), a text box among them.
///
/// An axis is computed, and so not bindable, when:
///
/// - its own keyword is `%` or `fit-content`;
/// - it is pinned at both ends by insets in a container with a box;
/// - it is an in-flow flex item's main axis with growth or a basis, or its cross
///   axis drawn stretched ([`stretched_across`]);
/// - it is an in-flow grid item stretched across its cell on that axis.
///
/// Asked of a [`crate::container::LayoutView`] so the commit can ask it of the tree
/// an edit leaves ([`keep_size_bindings`]). Not a measurement of the laid-out box:
/// shrink and `min-`/`max-` can squeeze an authored axis, and the binding keeps its
/// number (the CSS reading of `width`).
///
/// Judged in the mode in force; [`size_axes_authored_everywhere`] asks every
/// direction a bound parent can draw.
pub fn size_axes_authored(view: &dyn crate::container::LayoutView, id: NodeId) -> [bool; 2] {
    size_axes_authored_as(view, id, None)
}

/// [`size_axes_authored`] in every mode: an axis is authored only when it is under
/// each direction the parent's bound direction can take, since a frame set to
/// another mode lays it out that way.
pub fn size_axes_authored_everywhere(doc: &Document, id: NodeId) -> [bool; 2] {
    let view = crate::resolve::DocView(doc);
    let mut out = size_axes_authored(&view, id);
    let parent = doc.get(id).and_then(Node::parent);
    for d in parent.map_or_else(Vec::new, |p| directions_bound(doc, p)) {
        let a = size_axes_authored_as(&view, id, Some(d));
        out = [out[0] && a[0], out[1] && a[1]];
    }
    out
}

/// The directions flex container `id`'s bound direction names across every mode;
/// empty when it is not bound.
fn directions_bound(doc: &Document, id: NodeId) -> Vec<crate::container::FlexDirection> {
    use crate::container::{Display, FlexDirection};
    let Some(Display::Flex(f)) = doc.get(id).and_then(Node::display) else {
        return Vec::new();
    };
    let Some(v) = f.direction_var else {
        return Vec::new();
    };
    doc.variables()
        .every_value(v)
        .iter()
        .filter_map(|x| x.as_str().and_then(FlexDirection::from_word))
        .collect()
}

/// [`size_axes_authored`] with the parent's flex direction read as `direction`.
fn size_axes_authored_as(
    view: &dyn crate::container::LayoutView,
    id: NodeId,
    direction: Option<crate::container::FlexDirection>,
) -> [bool; 2] {
    use crate::container::{AlignItems, Dimension, Display};
    let Some(kind) = view.kind(id) else {
        return [false; 2];
    };
    if kind.box_size().is_none() {
        return [false; 2];
    }
    let item = view.item(id);
    let dims = [item.width, item.height];
    let mut out = dims.map(|d| matches!(d, Dimension::Auto | Dimension::Px(_)));
    let boxed = view.parent(id).is_some_and(|p| match view.kind(p) {
        Some(NodeKind::Artboard { .. }) => true,
        Some(NodeKind::Group) => view.display(p).is_some(),
        _ => false,
    });
    let ins = view.insets(id);
    if boxed && ins.left.is_some() && ins.right.is_some() {
        out[0] = false;
    }
    if boxed && ins.top.is_some() && ins.bottom.is_some() {
        out[1] = false;
    }
    if crate::container::parent_lays_out(view, id) && crate::container::in_flow(view, id) {
        let parent = view.parent(id).and_then(|p| view.display(p));
        match parent.as_deref() {
            Some(Display::Flex(flex)) => {
                let flex = crate::container::Flex {
                    direction: direction.unwrap_or(flex.direction),
                    ..*flex
                };
                let main = if flex.direction.is_row() { 0 } else { 1 };
                if item.grow > 0.0 || item.basis != Dimension::Auto {
                    out[main] = false;
                }
                if stretched_across(&flex, &item, &kind, false) {
                    out[1 - main] = false;
                }
            }
            Some(Display::Grid(grid)) => {
                let replaced = crate::container::is_replaced(view, id);
                let axes = [
                    (item.justify_self, grid.justify_items),
                    (item.align_self, grid.align_items),
                ];
                for (k, (own, items)) in axes.into_iter().enumerate() {
                    let normal = own.is_none() && items.is_none();
                    let stretched =
                        (normal && !replaced) || own.or(items) == Some(AlignItems::Stretch);
                    if stretched && dims[k] == Dimension::Auto {
                        out[k] = false;
                    }
                }
            }
            None => {}
        }
    }
    out
}

/// [`size_axes_authored_everywhere`] of `doc` as committed — asked before offering
/// a chip.
pub fn bindable_size_axes(doc: &Document, id: NodeId) -> [bool; 2] {
    size_axes_authored_everywhere(doc, id)
}

/// Bind layer `id`'s width and height to `vars` — `None` leaving an axis as it
/// is, [`bind_corners_ops`]' shape: a bound axis's literal is written 0. Empty for
/// a kind with no stored size, an axis something else sizes
/// ([`size_axes_authored_everywhere`]), or when nothing would change.
pub fn bind_size_ops(doc: &Document, id: NodeId, vars: crate::SizeVars) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(size) = node.kind().box_size() else {
        return Vec::new();
    };
    let authored = size_axes_authored_everywhere(doc, id);
    let mut next = node.size_vars();
    for k in 0..2 {
        if vars[k].is_some() && authored[k] {
            next[k] = vars[k];
        }
    }
    let mut s = [size.width, size.height];
    for k in 0..2 {
        if next[k].is_some() {
            s[k] = 0.0;
        }
    }
    let mut ops = Vec::new();
    if s != [size.width, size.height] {
        ops.push(Operation::SetGeometry {
            id,
            geometry: crate::GeometryPatch::Size(kurbo::Size::new(s[0], s[1])),
        });
    }
    if next != node.size_vars() {
        ops.push(Operation::SetSizeVars { id, vars: next });
    }
    ops
}

/// Detach the axes of layer `id` that `which` names to the sizes they are drawn
/// at, the other axis as it is. Empty when neither is bound.
pub fn detach_size_ops(doc: &Document, id: NodeId, which: [bool; 2]) -> Vec<Operation> {
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let Some(size) = node.kind().box_size() else {
        return Vec::new();
    };
    let mut vars = node.size_vars();
    if !(0..2).any(|k| which[k] && vars[k].is_some()) {
        return Vec::new();
    }
    let drawn = doc
        .size_drawn_in(doc.variables(), id, node.kind(), vars)
        .box_size()
        .unwrap_or(size);
    let (d, mut s) = ([drawn.width, drawn.height], [size.width, size.height]);
    for k in 0..2 {
        if which[k] && vars[k].is_some() {
            s[k] = d[k];
            vars[k] = None;
        }
    }
    vec![
        Operation::SetGeometry {
            id,
            geometry: crate::GeometryPatch::Size(kurbo::Size::new(s[0], s[1])),
        },
        Operation::SetSizeVars { id, vars },
    ]
}

/// The bindings layer `id` keeps when its size is written `written` —
/// [`keep_size_bindings`]' judgement, axis by axis; any axis not kept comes back
/// `None`. "What it draws" is its variable's number and, given `res`, the used size
/// a layout's shrink or min/max squeezed it to (what a writer of the other axis
/// carries forward). Shared with the preview (`absorb`'s `SetGeometry` arm).
pub fn kept_size_vars(
    doc: &Document,
    res: Option<&crate::resolve::Resolved>,
    id: NodeId,
    written: kurbo::Size,
) -> crate::SizeVars {
    let Some(node) = doc.get(id) else {
        return Default::default();
    };
    let bound = node.size_vars();
    let Some(literal) = node.kind().box_size() else {
        return Default::default();
    };
    let drawn = doc
        .size_drawn_in(doc.variables(), id, node.kind(), bound)
        .box_size()
        .unwrap_or(literal);
    let used = res
        .and_then(|r| r.used_kind(doc, id))
        .and_then(NodeKind::box_size)
        .unwrap_or(drawn);
    let (l, d, u, w) = (
        [literal.width, literal.height],
        [drawn.width, drawn.height],
        [used.width, used.height],
        [written.width, written.height],
    );
    std::array::from_fn(|k| bound[k].filter(|_| w[k] == d[k] || w[k] == l[k] || w[k] == u[k]))
}

/// [`keep_corner_bindings`]' rule for a width and a height, adding the
/// `SetSizeVars`. Propagation runs after it (`propagate::owed`).
///
/// An axis an edit makes computed is detached too (only a hand-set size is
/// bindable): a keyword set to `%`/`fit-content`, a second pin, growth, a basis or
/// stretch, a reparent into a layout, a layer shown or unmasked into the flow, a
/// bound layer pasted into a layout, a parent's direction bound or its variable's
/// cell written so that some mode lays the axis out. Asked of the tree the
/// transaction leaves ([`size_axes_authored_everywhere`] on a scratch copy), and
/// only when the transaction touches the layout of a bound layer or its parent, or
/// a cell; the literal it detaches to
/// is the size drawn before the edit. `res` is the layout `doc` was resolved to,
/// for [`kept_size_vars`]' used size.
pub fn keep_size_bindings(
    doc: &Document,
    res: Option<&crate::resolve::Resolved>,
    mut tx: Transaction,
) -> Transaction {
    let sets_vars: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetSizeVars { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let bound = |id: NodeId| {
        !sets_vars.contains(&id)
            && doc
                .get(id)
                .is_some_and(|n| n.size_vars().iter().any(Option::is_some))
    };
    let mut vars: FxHashMap<NodeId, crate::SizeVars> = FxHashMap::default();
    for op in tx.0.iter_mut() {
        let Operation::SetGeometry {
            id,
            geometry: crate::GeometryPatch::Size(size),
        } = op
        else {
            continue;
        };
        if !bound(*id) {
            continue;
        }
        let Some(node) = doc.get(*id) else { continue };
        let Some(literal) = node.kind().box_size() else {
            continue;
        };
        let v = vars.entry(*id).or_insert(node.size_vars());
        let kept = kept_size_vars(doc, res, *id, *size);
        if v[0].is_some() {
            if kept[0].is_some() {
                size.width = literal.width;
            } else {
                v[0] = None;
            }
        }
        if v[1].is_some() {
            if kept[1].is_some() {
                size.height = literal.height;
            } else {
                v[1] = None;
            }
        }
    }
    // The layout half: a bound layer whose layout, parent or place in the flow the
    // transaction writes, or that it brings in.
    let mut touched: Vec<NodeId> = Vec::new();
    let mut arrived: FxHashMap<NodeId, crate::SizeVars> = FxHashMap::default();
    for op in &tx.0 {
        match op {
            Operation::SetLayoutItem { id, .. }
            | Operation::SetInsets { id, .. }
            | Operation::Reparent { id, .. }
            | Operation::SetVisible { id, .. }
            | Operation::SetVisibleVar { id, .. }
            | Operation::SetMask { id, .. } => touched.push(*id),
            Operation::SetDisplay { id, .. } => {
                if let Some(n) = doc.get(*id) {
                    touched.extend(n.children().iter().copied());
                }
            }
            Operation::InsertSubtree { nodes, .. } => {
                for n in nodes {
                    if !sets_vars.contains(&n.id) && n.size_vars.iter().any(Option::is_some) {
                        arrived.insert(n.id, n.size_vars);
                    }
                }
            }
            _ => {}
        }
    }
    // A string cell can turn a bound direction in some mode.
    if tx.0.iter().any(writes_strings) {
        for n in doc.node_map().values() {
            if matches!(n.display(), Some(crate::container::Display::Flex(f)) if f.direction_var.is_some())
            {
                touched.extend(n.children().iter().copied());
            }
        }
    }
    touched.retain(|id| bound(*id));
    touched.extend(arrived.keys().copied());
    touched.sort();
    touched.dedup();
    let mut extra: Vec<Operation> = Vec::new();
    if !touched.is_empty() {
        let mut after = doc.clone();
        // Unchecked: a link the commit's later passes cut fails `component::check` until then.
        if after.apply_unchecked(&tx).is_ok() {
            for id in touched {
                // Gone by the end of the edit: a write to it would fail the commit.
                let Some(kept) = after.get(id) else {
                    continue;
                };
                let before = doc.get(id).map(|n| n.size_vars());
                let Some(start) = before.or_else(|| arrived.get(&id).copied()) else {
                    continue;
                };
                let authored = size_axes_authored_everywhere(&after, id);
                let v = vars.entry(id).or_insert(start);
                let which = [
                    v[0].is_some() && !authored[0],
                    v[1].is_some() && !authored[1],
                ];
                if !which.iter().any(|w| *w) {
                    continue;
                }
                let drawn = match before {
                    Some(_) => doc.resolved_kind(id),
                    None => after.resolved_kind(id),
                }
                .and_then(|k| k.box_size())
                .unwrap_or_default();
                let Some(mut s) = kept.kind().box_size() else {
                    continue;
                };
                if which[0] {
                    s.width = drawn.width;
                    v[0] = None;
                }
                if which[1] {
                    s.height = drawn.height;
                    v[1] = None;
                }
                extra.push(Operation::SetGeometry {
                    id,
                    geometry: crate::GeometryPatch::Size(s),
                });
            }
        }
    }
    tx.0.extend(extra);
    let mut ids: Vec<NodeId> = vars.keys().copied().collect();
    ids.sort();
    for id in ids {
        let v = vars[&id];
        let had = doc
            .get(id)
            .map(|n| n.size_vars())
            .or_else(|| arrived.get(&id).copied());
        if had.is_some_and(|had| had != v) {
            tx.0.push(Operation::SetSizeVars { id, vars: v });
        }
    }
    tx
}

/// Bind text `id`'s slots to `vars` (`variable::TextVars`) — `None` leaving a
/// slot as it is, [`bind_size_ops`]' shape: a bound slot's literal is written
/// empty or 0 (`variable::clear_text_slot_number`).
///
/// Binding the content clears the spans and paragraph spans (a byte range cannot
/// index a string whose length changes with the mode); binding a default clears
/// the runs or paragraphs with a value of their own. The slots a text style holds
/// (`variable::TEXT_STYLED`) are not bound under one, which holds plain values.
/// Empty for a non-text layer or when nothing changes.
pub fn bind_text_ops(doc: &Document, id: NodeId, vars: crate::TextVars) -> Vec<Operation> {
    use crate::variable::{TEXT_CONTENT, TEXT_FAMILY, TEXT_PARAGRAPH_SPACING};
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let NodeKind::Text {
        content,
        style,
        spans,
        para_spans,
        paragraph,
        ..
    } = node.kind()
    else {
        return Vec::new();
    };
    let styled = node.styles().text.is_some();
    let mut next = node.text_vars();
    for (k, v) in vars.iter().enumerate() {
        if v.is_some() && !(styled && crate::variable::TEXT_STYLED.contains(&k)) {
            next[k] = *v;
        }
    }
    if next == node.text_vars() {
        return Vec::new();
    }
    let mut ops = Vec::new();
    // Only a slot bound now is cleared, against the defaults as they stand: a
    // span list canonicalizes what it is given, and a size or weight of 0 — a
    // bound slot's literal — would come back a run of the smallest one over the
    // whole text.
    let numbers: Vec<usize> = (crate::variable::TEXT_SIZE..next.len())
        .filter(|k| next[*k].is_some() && node.text_vars()[*k].is_none())
        .collect();
    let mut spans2 = spans.clone();
    let mut para_spans2 = para_spans.clone();
    if next[TEXT_CONTENT].is_some() {
        spans2 = Default::default();
        para_spans2 = Default::default();
    } else {
        let all = 0..content.len();
        if next[TEXT_FAMILY].is_some() {
            spans2.clear(all.clone(), crate::typography::CharAttrKind::Family, style);
        }
        for kind in numbers
            .iter()
            .filter_map(|k| crate::variable::text_slot_attr(*k))
        {
            spans2.clear(all.clone(), kind, style);
        }
        if next[TEXT_PARAGRAPH_SPACING].is_some() {
            para_spans2.clear(all, crate::typography::ParaAttrKind::Spacing, paragraph);
        }
    }
    let mut style2 = (**style).clone();
    let mut paragraph2 = paragraph.clone();
    if next[TEXT_FAMILY].is_some() {
        style2.font_family.clear();
    }
    for k in numbers {
        crate::variable::clear_text_slot_number(k, &mut style2, &mut paragraph2);
    }
    if style2 != **style || spans2 != *spans {
        ops.push(Operation::SetTextStyle {
            id,
            style: style2,
            spans: Some(spans2.clone()),
        });
    }
    // A bound content's spans go with its `SetText` below.
    let own_spans = next[TEXT_CONTENT].is_none();
    if paragraph2 != *paragraph || (own_spans && para_spans2 != *para_spans) {
        ops.push(Operation::SetParagraphStyle {
            id,
            paragraph: paragraph2,
            spans: own_spans.then_some(para_spans2),
        });
    }
    if next[TEXT_CONTENT].is_some()
        && (!content.is_empty() || !spans2.is_empty() || !para_spans.is_empty())
    {
        ops.push(Operation::SetText {
            id,
            content: String::new(),
            spans: Default::default(),
            para_spans: Default::default(),
        });
    }
    ops.push(Operation::SetTextVars { id, vars: next });
    ops
}

/// Detach the slots of text `id` that `which` names to the strings and numbers
/// they are drawn with, the others as they are. Empty when none of them is bound.
pub fn detach_text_ops(doc: &Document, id: NodeId, which: [bool; 7]) -> Vec<Operation> {
    detach_text_ops_in(doc, doc.variables(), id, which)
}

/// [`detach_text_ops`] against table `t`, the one a variable's delete detaches
/// against (`crate::variable::remove_ops`).
pub fn detach_text_ops_in(
    doc: &Document,
    t: &crate::Variables,
    id: NodeId,
    which: [bool; 7],
) -> Vec<Operation> {
    use crate::variable::TEXT_CONTENT;
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let mut vars = node.text_vars();
    if !(0..vars.len()).any(|k| which[k] && vars[k].is_some()) {
        return Vec::new();
    }
    let NodeKind::Text {
        style,
        spans,
        para_spans,
        paragraph,
        ..
    } = node.kind()
    else {
        return Vec::new();
    };
    let drawn = doc.text_drawn_in(t, id, node.kind(), vars);
    let mut kind = node.kind().clone();
    for k in 0..vars.len() {
        if which[k] && vars[k].is_some() {
            crate::variable::copy_text_slot(k, &drawn, &mut kind);
            vars[k] = None;
        }
    }
    let NodeKind::Text {
        content: content2,
        style: style2,
        paragraph: paragraph2,
        ..
    } = kind
    else {
        return Vec::new();
    };
    let mut ops = Vec::new();
    if style2 != *style {
        ops.push(Operation::SetTextStyle {
            id,
            style: *style2,
            spans: Some(spans.clone()),
        });
    }
    if paragraph2 != *paragraph {
        ops.push(Operation::SetParagraphStyle {
            id,
            paragraph: paragraph2,
            spans: Some(para_spans.clone()),
        });
    }
    if which[TEXT_CONTENT] && node.text_vars()[TEXT_CONTENT].is_some() {
        ops.push(Operation::SetText {
            id,
            content: content2,
            spans: spans.clone(),
            para_spans: para_spans.clone(),
        });
    }
    ops.push(Operation::SetTextVars { id, vars });
    ops
}

/// [`keep_corner_bindings`]' rule for the text ops, per field:
///
/// - The content. A `SetText` writing the drawn string with no spans stays bound,
///   its literal put back empty (an unedited text session writes exactly that).
///   One half, as [`keep_visible_bindings`]: the empty literal is what a text
///   emptied on purpose writes. Styling a range writes spans that index the drawn
///   string, so a `SetTextSpans` or `SetParagraphSpans` that leaves any is
///   rewritten into a `SetText` of the drawn string carrying them.
/// - The family and the type numbers. A `SetTextStyle` (or, for the paragraph
///   spacing, a `SetParagraphStyle`) writing the drawn value or the literal stays
///   bound, its literal put back (every Type card row writes the whole style);
///   any other value detaches. A run or paragraph with a value of its own is a
///   span, and the default stays bound under it. Applying a text style detaches
///   the slots it holds (`variable::TEXT_STYLED`): the style holds plain values,
///   which `crate::style::settle` then writes.
pub fn keep_text_bindings(doc: &Document, mut tx: Transaction) -> Transaction {
    use crate::variable::{TEXT_CONTENT, TEXT_FAMILY, TEXT_PARAGRAPH_SPACING, TEXT_SIZE};
    let sets_var: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetTextVars { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let mut vars: FxHashMap<NodeId, crate::TextVars> = FxHashMap::default();
    let bound = |id: NodeId| -> Option<(&Node, NodeKind)> {
        if sets_var.contains(&id) {
            return None;
        }
        let node = doc.get(id)?;
        if node.text_vars().iter().all(Option::is_none) {
            return None;
        }
        let drawn = doc.resolved_kind(id)?.into_owned();
        matches!(drawn, NodeKind::Text { .. }).then_some((node, drawn))
    };
    let drawn_content = |k: &NodeKind| match k {
        NodeKind::Text { content, .. } => content.clone(),
        _ => String::new(),
    };
    for op in tx.0.iter_mut() {
        match op {
            Operation::SetText {
                id,
                content,
                spans,
                para_spans,
            } => {
                let Some((node, drawn)) = bound(*id) else {
                    continue;
                };
                if node.text_vars()[TEXT_CONTENT].is_none() {
                    continue;
                }
                let plain = spans.is_empty() && para_spans.is_empty();
                if plain && *content == drawn_content(&drawn) {
                    content.clear();
                } else {
                    vars.entry(*id).or_insert(node.text_vars())[TEXT_CONTENT] = None;
                }
            }
            Operation::SetTextSpans { id, spans } if !spans.is_empty() => {
                let id = *id;
                let Some((node, drawn)) = bound(id) else {
                    continue;
                };
                if node.text_vars()[TEXT_CONTENT].is_none() {
                    continue;
                }
                let NodeKind::Text { para_spans, .. } = node.kind() else {
                    continue;
                };
                let spans = std::mem::take(spans);
                *op = Operation::SetText {
                    id,
                    content: drawn_content(&drawn),
                    spans,
                    para_spans: para_spans.clone(),
                };
                vars.entry(id).or_insert(node.text_vars())[TEXT_CONTENT] = None;
            }
            Operation::SetParagraphSpans { id, spans } if !spans.is_empty() => {
                let id = *id;
                let Some((node, drawn)) = bound(id) else {
                    continue;
                };
                if node.text_vars()[TEXT_CONTENT].is_none() {
                    continue;
                }
                let NodeKind::Text { spans: chars, .. } = node.kind() else {
                    continue;
                };
                let para_spans = std::mem::take(spans);
                *op = Operation::SetText {
                    id,
                    content: drawn_content(&drawn),
                    spans: chars.clone(),
                    para_spans,
                };
                vars.entry(id).or_insert(node.text_vars())[TEXT_CONTENT] = None;
            }
            Operation::SetTextStyle { id, style, .. } => {
                let Some((node, drawn)) = bound(*id) else {
                    continue;
                };
                let (
                    NodeKind::Text {
                        style: literal,
                        paragraph,
                        ..
                    },
                    NodeKind::Text { style: drawn, .. },
                ) = (node.kind(), &drawn)
                else {
                    continue;
                };
                let v = node.text_vars();
                if v[TEXT_FAMILY].is_some() {
                    if style.font_family.is_empty() || style.font_family == drawn.font_family {
                        style.font_family.clear();
                    } else {
                        vars.entry(*id).or_insert(v)[TEXT_FAMILY] = None;
                    }
                }
                for k in TEXT_SIZE..TEXT_PARAGRAPH_SPACING {
                    if v[k].is_none() {
                        continue;
                    }
                    let same = |a: &crate::typography::TextStyle| {
                        crate::variable::text_slot_eq(k, (style, paragraph), (a, paragraph))
                    };
                    if same(literal) || same(drawn) {
                        let mut p = paragraph.clone();
                        crate::variable::clear_text_slot_number(k, style, &mut p);
                    } else {
                        vars.entry(*id).or_insert(v)[k] = None;
                    }
                }
            }
            Operation::SetParagraphStyle { id, paragraph, .. } => {
                let Some((node, drawn)) = bound(*id) else {
                    continue;
                };
                let (
                    NodeKind::Text {
                        paragraph: literal,
                        style,
                        ..
                    },
                    NodeKind::Text {
                        paragraph: drawn, ..
                    },
                ) = (node.kind(), &drawn)
                else {
                    continue;
                };
                let v = node.text_vars();
                if v[TEXT_PARAGRAPH_SPACING].is_none() {
                    continue;
                }
                if paragraph.spacing == literal.spacing || paragraph.spacing == drawn.spacing {
                    let mut s = (**style).clone();
                    crate::variable::clear_text_slot_number(
                        TEXT_PARAGRAPH_SPACING,
                        &mut s,
                        paragraph,
                    );
                } else {
                    vars.entry(*id).or_insert(v)[TEXT_PARAGRAPH_SPACING] = None;
                }
            }
            Operation::SetTypeStyle { id, style: Some(_) } => {
                let Some((node, _)) = bound(*id) else {
                    continue;
                };
                let v = node.text_vars();
                for k in crate::variable::TEXT_STYLED {
                    if v[k].is_some() {
                        vars.entry(*id).or_insert(v)[k] = None;
                    }
                }
            }
            _ => {}
        }
    }
    let mut ids: Vec<NodeId> = vars.keys().copied().collect();
    ids.sort();
    for id in ids {
        let v = vars[&id];
        if doc.get(id).is_some_and(|n| n.text_vars() != v) {
            tx.0.push(Operation::SetTextVars { id, vars: v });
        }
    }
    tx
}
