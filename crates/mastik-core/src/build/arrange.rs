//! Arranging layers: align, distribute, tidy and respace, flip and the basis a
//! transform's rotation, skew and mirror are read from, and z-order.

use crate::document::Document;
use crate::id::NodeId;
use crate::op::{Operation, Transaction};
use crate::query::pivot_world;
use crate::resolve::Resolved;
use kurbo::{Affine, Point, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{affine_is_finite, outermost, try_local_for_world};

// --- arrangement: align, distribute, z-order ------------------------------

/// Which axis an arrangement command works along.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    X,
    Y,
}

/// Which edge of the target box a selection aligns to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Min,
    Mid,
    Max,
}

/// Align each of `ids` to `target` along one axis.
///
/// `target` is the caller's business (a UI policy): the selection's union, or the
/// container's box for one layer.
pub fn align(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    target: kurbo::Rect,
    axis: Axis,
    edge: Edge,
) -> Transaction {
    let mut ops = Vec::new();
    for id in outermost(doc, ids) {
        let Some(b) = res.world_bounds(id) else {
            continue;
        };
        let delta = match (axis, edge) {
            (Axis::X, Edge::Min) => Vec2::new(target.min_x() - b.min_x(), 0.0),
            (Axis::X, Edge::Mid) => Vec2::new(target.center().x - b.center().x, 0.0),
            (Axis::X, Edge::Max) => Vec2::new(target.max_x() - b.max_x(), 0.0),
            (Axis::Y, Edge::Min) => Vec2::new(0.0, target.min_y() - b.min_y()),
            (Axis::Y, Edge::Mid) => Vec2::new(0.0, target.center().y - b.center().y),
            (Axis::Y, Edge::Max) => Vec2::new(0.0, target.max_y() - b.max_y()),
        };
        push_offset(doc, res, id, delta, &mut ops);
    }
    Transaction(ops)
}

/// A box's leading edge along one axis — the edge an arrangement lays out from.
fn lead(r: &kurbo::Rect, axis: Axis) -> f64 {
    match axis {
        Axis::X => r.min_x(),
        Axis::Y => r.min_y(),
    }
}

/// A box's size along one axis.
fn extent(r: &kurbo::Rect, axis: Axis) -> f64 {
    match axis {
        Axis::X => r.width(),
        Axis::Y => r.height(),
    }
}

/// A move along one axis only.
fn along(axis: Axis, d: f64) -> Vec2 {
    match axis {
        Axis::X => Vec2::new(d, 0.0),
        Axis::Y => Vec2::new(0.0, d),
    }
}

/// The outermost members of `ids` that have world bounds, sorted by where they
/// already sit along `axis`, so arranging a set never reorders it: whatever is
/// leftmost stays leftmost. [`distribute`] and [`distribute_spacing`] share it;
/// [`gaps_along`] sorts the same way over boxes it is handed.
fn sorted_along(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    axis: Axis,
) -> Vec<(NodeId, kurbo::Rect)> {
    let mut boxes: Vec<(NodeId, kurbo::Rect)> = outermost(doc, ids)
        .into_iter()
        .filter_map(|id| res.world_bounds(id).map(|b| (id, b)))
        .collect();
    boxes.sort_by(|a, b| lead(&a.1, axis).total_cmp(&lead(&b.1, axis)));
    boxes
}

/// Space `ids` evenly along one axis: the outermost two stay put and the gaps
/// between every pair come out equal.
///
/// Equal gaps, not equal centres, and only while the layers fit in their own span:
/// once they overlap more, equal gaps and left-to-right order are incompatible and
/// the order is kept by spacing the leading edges evenly instead. Needs three
/// layers. No key layer, unlike [`distribute_spacing`]: the extremes are set by
/// where layers already sit.
pub fn distribute(doc: &Document, res: &Resolved, ids: &[NodeId], axis: Axis) -> Transaction {
    let boxes = sorted_along(doc, res, ids, axis);
    if boxes.len() < 3 {
        return Transaction(Vec::new());
    }
    let first_lead = lead(&boxes[0].1, axis);
    // The greatest trailing edge, not the last box's (a wide background rect).
    let span = boxes
        .iter()
        .map(|(_, b)| lead(b, axis) + extent(b, axis))
        .fold(f64::NEG_INFINITY, f64::max)
        - first_lead;
    let occupied: f64 = boxes.iter().map(|(_, b)| extent(b, axis)).sum();
    let gap = (span - occupied) / (boxes.len() - 1) as f64;

    let mut ops = Vec::new();
    if gap >= 0.0 {
        let mut cursor = first_lead;
        for (id, b) in &boxes {
            push_offset(doc, res, *id, along(axis, cursor - lead(b, axis)), &mut ops);
            cursor += extent(b, axis) + gap;
        }
        return Transaction(ops);
    }

    // Overlap: the order is the promise to keep (equal gaps would swap two icons),
    // so space the leading edges evenly, leaving the first and last in place.
    let step = (lead(&boxes[boxes.len() - 1].1, axis) - first_lead) / (boxes.len() - 1) as f64;
    for (i, (id, b)) in boxes.iter().enumerate() {
        let want = first_lead + step * i as f64;
        push_offset(doc, res, *id, along(axis, want - lead(b, axis)), &mut ops);
    }
    Transaction(ops)
}

/// *Tidy up*: lay `ids` out as the grid they are roughly in, with even gaps.
/// The outermost members with bounds move; [`tidy_moves`] is the arithmetic.
pub fn tidy_up(doc: &Document, res: &Resolved, ids: &[NodeId]) -> Transaction {
    let boxes: Vec<(NodeId, kurbo::Rect)> = outermost(doc, ids)
        .into_iter()
        .filter_map(|id| res.world_bounds(id).map(|b| (id, b)))
        .collect();
    let rects: Vec<kurbo::Rect> = boxes.iter().map(|(_, b)| *b).collect();
    let mut ops = Vec::new();
    for ((id, _), delta) in boxes.iter().zip(tidy_moves(&rects)) {
        push_offset(doc, res, *id, delta, &mut ops);
    }
    Transaction(ops)
}

/// How far each of `boxes` moves to tidy them into a grid, in the same order.
///
/// Rows and columns are clusters of box centres ([`tidy_bands`]). When no two
/// boxes share a row and a column, and some row spans every column, each box
/// keeps its cell and an empty cell stays empty; otherwise the rows are refilled
/// in reading order. A column is as wide
/// as its widest box and a row as tall as its tallest, each box centred in its
/// cell. The gaps are the median of the gaps already there between neighbouring
/// columns and rows, never negative, one axis borrowing the other's when it has
/// none. The grid's
/// top-left is the union's, so a tidy set does not move and tidying twice is
/// tidying once.
pub fn tidy_moves(boxes: &[kurbo::Rect]) -> Vec<Vec2> {
    let n = boxes.len();
    if n < 2 {
        return vec![Vec2::ZERO; n];
    }
    let rows = tidy_bands(boxes, Axis::Y);
    let cols = tidy_bands(boxes, Axis::X);
    // Cells are kept only when one row already spans every column: bricks, whose
    // rows sit between each other's columns, find twice the columns a row has.
    let longest_row = (0..n)
        .map(|i| rows.iter().filter(|r| **r == rows[i]).count())
        .max()
        .unwrap_or(0);
    let col_bands = cols.iter().max().map_or(0, |c| c + 1);
    let mut taken = std::collections::HashSet::new();
    let fits = col_bands <= longest_row && (0..n).all(|i| taken.insert((rows[i], cols[i])));
    let cell: Vec<(usize, usize)> = if fits {
        (0..n).map(|i| (rows[i], cols[i])).collect()
    } else {
        let mut cell = vec![(0, 0); n];
        for r in 0..=rows.iter().copied().max().unwrap_or(0) {
            let mut members: Vec<usize> = (0..n).filter(|i| rows[*i] == r).collect();
            members.sort_by(|a, b| boxes[*a].center().x.total_cmp(&boxes[*b].center().x));
            for (c, i) in members.into_iter().enumerate() {
                cell[i] = (r, c);
            }
        }
        cell
    };
    // Every band holds a box, so no row or column of the grid is empty.
    let row_count = cell.iter().map(|c| c.0 + 1).max().unwrap_or(0);
    let col_count = cell.iter().map(|c| c.1 + 1).max().unwrap_or(0);

    let mut widths = vec![0.0f64; col_count];
    let mut heights = vec![0.0f64; row_count];
    for (i, (r, c)) in cell.iter().enumerate() {
        widths[*c] = widths[*c].max(boxes[i].width());
        heights[*r] = heights[*r].max(boxes[i].height());
    }

    // The gaps there are now, between successive columns and successive rows:
    // the far edge of one band to the near edge of the next. Between bands rather
    // than boxes, so a box narrower than its column, inset once tidied, does not
    // read as a wider gap the next time.
    let band_gaps = |count: usize,
                     of: &dyn Fn(usize) -> usize,
                     near: fn(&kurbo::Rect) -> f64,
                     far: fn(&kurbo::Rect) -> f64| {
        let mut gaps = Vec::new();
        for k in 1..count {
            let end = (0..n).filter(|i| of(*i) == k - 1).map(|i| far(&boxes[i]));
            let start = (0..n).filter(|i| of(*i) == k).map(|i| near(&boxes[i]));
            let (end, start) = (
                end.fold(f64::NEG_INFINITY, f64::max),
                start.fold(f64::INFINITY, f64::min),
            );
            gaps.push(start - end);
        }
        gaps
    };
    // Refilled columns are not bands the user made (a brick's row sits between
    // the next row's columns), so the gaps across are read box to box within
    // each row instead.
    let mut h_gaps = if fits {
        band_gaps(col_count, &|i| cell[i].1, |b| b.x0, |b| b.x1)
    } else {
        let mut gaps = Vec::new();
        for r in 0..row_count {
            let mut row: Vec<&kurbo::Rect> = (0..n)
                .filter(|i| cell[*i].0 == r)
                .map(|i| &boxes[i])
                .collect();
            row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            gaps.extend(row.windows(2).map(|w| w[1].x0 - w[0].x1));
        }
        gaps
    };
    let mut v_gaps = band_gaps(row_count, &|i| cell[i].0, |b| b.y0, |b| b.y1);
    let (h, v) = (median(&mut h_gaps), median(&mut v_gaps));
    let (h, v) = match (h, v) {
        (Some(h), Some(v)) => (h, v),
        (Some(h), None) => (h, h),
        (None, Some(v)) => (v, v),
        (None, None) => (0.0, 0.0),
    };
    let (h, v) = (h.max(0.0), v.max(0.0));

    let x0 = boxes.iter().map(|b| b.x0).fold(f64::INFINITY, f64::min);
    let y0 = boxes.iter().map(|b| b.y0).fold(f64::INFINITY, f64::min);
    let starts = |sizes: &[f64], from: f64, gap: f64| {
        let mut at = from;
        sizes
            .iter()
            .map(|s| {
                let here = at;
                at += s + gap;
                here
            })
            .collect::<Vec<f64>>()
    };
    // The first column's widest box lands on `x0` and the first row's tallest on
    // `y0`, so the union's top-left holds still.
    let (xs, ys) = (starts(&widths, x0, h), starts(&heights, y0, v));
    (0..n)
        .map(|i| {
            let (r, c) = cell[i];
            let b = boxes[i];
            let x = xs[c] + (widths[c] - b.width()) / 2.0;
            let y = ys[r] + (heights[r] - b.height()) / 2.0;
            Vec2::new(x - b.x0, y - b.y0)
        })
        .collect()
}

/// Which band along `axis` each box falls in, numbered from the top or left.
///
/// Boxes are taken in order of their centre; one joins the band being built
/// while its centre is within half the band's tallest (or widest) box of the
/// band's mean centre, else it starts the next band. Half a box, so a row of
/// cards jittered by a few pixels is one row, and two rows touching are two.
fn tidy_bands(boxes: &[kurbo::Rect], axis: Axis) -> Vec<usize> {
    let centre = |b: &kurbo::Rect| match axis {
        Axis::X => b.center().x,
        Axis::Y => b.center().y,
    };
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|a, b| centre(&boxes[*a]).total_cmp(&centre(&boxes[*b])));
    let mut band = vec![0usize; boxes.len()];
    let (mut current, mut sum, mut count, mut size) = (0usize, 0.0f64, 0usize, 0.0f64);
    for i in order {
        let c = centre(&boxes[i]);
        let s = extent(&boxes[i], axis);
        if count > 0 && (c - sum / count as f64).abs() > size.max(s) / 2.0 {
            current += 1;
            (sum, count, size) = (0.0, 0, 0.0);
        }
        band[i] = current;
        sum += c;
        count += 1;
        size = size.max(s);
    }
    band
}

/// The median of `xs`, `None` when empty. Sorts in place.
fn median(xs: &mut [f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    let mid = xs.len() / 2;
    Some(if xs.len() % 2 == 1 {
        xs[mid]
    } else {
        (xs[mid - 1] + xs[mid]) / 2.0
    })
}

/// The gap between each neighbouring pair of these boxes along `axis`, sorting
/// them by where they sit first.
///
/// One fewer number than there are boxes, empty below two; negative where two
/// overlap. Over boxes rather than ids because core only has the committed tree and
/// a field would sit still through its own drag (the panel feeds it
/// `session::preview_world_bounds`).
pub fn gaps_along(boxes: &[kurbo::Rect], axis: Axis) -> Vec<f64> {
    let mut sorted = boxes.to_vec();
    sorted.sort_by(|a, b| lead(a, axis).total_cmp(&lead(b, axis)));
    sorted
        .windows(2)
        .map(|pair| lead(&pair[1], axis) - (lead(&pair[0], axis) + extent(&pair[0], axis)))
        .collect()
}

/// Put exactly `gap` between each neighbouring pair of `ids` along `axis`,
/// holding `anchor` where it is.
///
/// Naming the gap frees the run to slide, so `anchor` holds still while earlier
/// members pack backwards from it and later ones forwards; an absent or non-member
/// `anchor` falls back to the first layer. Two layers is enough. Nothing is
/// clamped; a negative `gap` overlaps.
pub fn distribute_spacing(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    axis: Axis,
    anchor: Option<NodeId>,
    gap: f64,
) -> Transaction {
    let boxes = sorted_along(doc, res, ids, axis);
    if boxes.len() < 2 || !gap.is_finite() {
        return Transaction(Vec::new());
    }
    let at = anchor
        .and_then(|k| boxes.iter().position(|(id, _)| *id == k))
        .unwrap_or(0);

    let mut ops = Vec::new();
    let mut cursor = lead(&boxes[at].1, axis) + extent(&boxes[at].1, axis) + gap;
    for (id, b) in &boxes[at + 1..] {
        push_offset(doc, res, *id, along(axis, cursor - lead(b, axis)), &mut ops);
        cursor += extent(b, axis) + gap;
    }
    let mut cursor = lead(&boxes[at].1, axis);
    for (id, b) in boxes[..at].iter().rev() {
        let start = cursor - gap - extent(b, axis);
        push_offset(doc, res, *id, along(axis, start - lead(b, axis)), &mut ops);
        cursor = start;
    }
    Transaction(ops)
}

/// How far two gaps may differ and still read as one, in world units.
const EVEN_GAP: f64 = 0.5;

/// A loose set of boxes read as a row, a column or a grid with even gaps: what a
/// selection's spacing handles drag ([`arrangement`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    /// Each box's cell, `(row, column)`, in the order the boxes were given.
    pub cells: Vec<(usize, usize)>,
    /// Each column's extent along x, left to right: its boxes' union.
    pub cols: Vec<(f64, f64)>,
    /// Each row's extent along y, top to bottom.
    pub rows: Vec<(f64, f64)>,
    /// The gap between neighbouring columns, `None` with one column.
    pub col_gap: Option<f64>,
    /// The gap between neighbouring rows, `None` with one row.
    pub row_gap: Option<f64>,
}

impl Arrangement {
    /// The bands of `axis` (`X`: the columns) and that axis's gap.
    pub fn bands(&self, axis: Axis) -> (&[(f64, f64)], Option<f64>) {
        match axis {
            Axis::X => (&self.cols, self.col_gap),
            Axis::Y => (&self.rows, self.row_gap),
        }
    }

    /// The boxes in reading order, row by row: the slots a reorder moves through.
    pub fn reading_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.cells.len()).collect();
        order.sort_by_key(|i| self.cells[*i]);
        order
    }
}

/// `boxes` as a row, a column or a grid whose gaps are even, or `None`.
///
/// Rows and columns are *Tidy up*'s clusters ([`tidy_bands`]). Each box must have
/// a cell of its own, no column may overlap the next nor any row, and the gaps
/// between neighbouring columns must agree to [`EVEN_GAP`], as must those between
/// rows; uneven gaps answer `None`, since dragging them would first snap them even.
/// Needs two boxes.
pub fn arrangement(boxes: &[kurbo::Rect]) -> Option<Arrangement> {
    if boxes.len() < 2 {
        return None;
    }
    let row_of = tidy_bands(boxes, Axis::Y);
    let col_of = tidy_bands(boxes, Axis::X);
    let cells: Vec<(usize, usize)> = row_of.into_iter().zip(col_of).collect();
    let mut taken = std::collections::HashSet::new();
    if !cells.iter().all(|c| taken.insert(*c)) {
        return None;
    }
    let spans = |axis: Axis, band: &dyn Fn(usize) -> usize| {
        let count = (0..boxes.len()).map(|i| band(i) + 1).max().unwrap_or(0);
        let mut out = vec![(f64::INFINITY, f64::NEG_INFINITY); count];
        for (i, b) in boxes.iter().enumerate() {
            let s = &mut out[band(i)];
            s.0 = s.0.min(lead(b, axis));
            s.1 = s.1.max(lead(b, axis) + extent(b, axis));
        }
        out
    };
    let cols = spans(Axis::X, &|i| cells[i].1);
    let rows = spans(Axis::Y, &|i| cells[i].0);
    let even = |bands: &[(f64, f64)]| -> Option<Option<f64>> {
        let gaps: Vec<f64> = bands.windows(2).map(|w| w[1].0 - w[0].1).collect();
        if gaps.is_empty() {
            return Some(None);
        }
        let (lo, hi) = gaps
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), g| {
                (l.min(*g), h.max(*g))
            });
        (lo >= 0.0 && hi - lo <= EVEN_GAP)
            .then(|| Some(gaps.iter().sum::<f64>() / gaps.len() as f64))
    };
    let col_gap = even(&cols)?;
    let row_gap = even(&rows)?;
    Some(Arrangement {
        cells,
        cols,
        rows,
        col_gap,
        row_gap,
    })
}

/// How far each box of `arr` moves for every gap along `axis` to be `gap`, the
/// band holding box `anchor` staying put: the bands before it pack backwards from
/// it and those after forwards, as [`distribute_spacing`] packs a row.
pub fn respaced(arr: &Arrangement, axis: Axis, anchor: usize, gap: f64) -> Vec<Vec2> {
    let (bands, _) = arr.bands(axis);
    let band_of = |i: usize| match axis {
        Axis::X => arr.cells[i].1,
        Axis::Y => arr.cells[i].0,
    };
    let a = arr.cells.get(anchor).map_or(0, |_| band_of(anchor));
    let mut start: Vec<f64> = bands.iter().map(|b| b.0).collect();
    for k in a + 1..bands.len() {
        start[k] = start[k - 1] + (bands[k - 1].1 - bands[k - 1].0) + gap;
    }
    for k in (0..a).rev() {
        start[k] = start[k + 1] - gap - (bands[k].1 - bands[k].0);
    }
    (0..arr.cells.len())
        .map(|i| {
            let k = band_of(i);
            along(axis, start[k] - bands[k].0)
        })
        .collect()
}

/// How far each of `boxes` (read as `arr`) moves for box `from` to take slot `to`
/// of the reading order, the boxes between sliding over one slot.
///
/// A row or a column is packed again from its first slot, each slot keeping the
/// gap it had after it, so boxes of different sizes keep the gaps and whole units
/// stay whole; each box keeps its place across the run. In a grid a box lands
/// centred on where the slot's box was. A box let go in its own slot moves nothing.
pub fn reordered(boxes: &[kurbo::Rect], arr: &Arrangement, from: usize, to: usize) -> Vec<Vec2> {
    let slots = arr.reading_order();
    let mut order = slots.clone();
    let Some(at) = order.iter().position(|i| *i == from) else {
        return vec![Vec2::ZERO; boxes.len()];
    };
    order.remove(at);
    order.insert(to.min(order.len()), from);
    let mut moves = vec![Vec2::ZERO; boxes.len()];
    if order == slots {
        return moves;
    }
    let line = match (arr.cols.len(), arr.rows.len()) {
        (_, 1) => Some(Axis::X),
        (1, _) => Some(Axis::Y),
        _ => None,
    };
    match line {
        Some(axis) => {
            let gaps: Vec<f64> = slots
                .windows(2)
                .map(|w| {
                    lead(&boxes[w[1]], axis) - lead(&boxes[w[0]], axis) - extent(&boxes[w[0]], axis)
                })
                .collect();
            let mut cursor = lead(&boxes[slots[0]], axis);
            for (k, i) in order.into_iter().enumerate() {
                moves[i] = along(axis, cursor - lead(&boxes[i], axis));
                cursor += extent(&boxes[i], axis) + gaps.get(k).copied().unwrap_or(0.0);
            }
        }
        None => {
            for (slot, i) in slots.iter().zip(order) {
                moves[i] = boxes[*slot].center() - boxes[i].center();
            }
        }
    }
    moves
}

/// The moves `deltas` (world space, one per member of `ids`) as one transaction.
pub fn offsets(doc: &Document, res: &Resolved, ids: &[NodeId], deltas: &[Vec2]) -> Transaction {
    let mut ops = Vec::new();
    for (id, d) in ids.iter().zip(deltas) {
        push_offset(doc, res, *id, *d, &mut ops);
    }
    Transaction(ops)
}

/// Mirror `ids` across the centreline of the box they occupy.
///
/// `Axis::X` is the horizontal flip (the mirror line is vertical). One layer flips
/// in place; several about their union. The reflection is written into the
/// transform, which §5.6 permits.
///
/// A single layer whose pivot has been moved mirrors about it instead
/// ([`crate::Pivot`]); an unset pivot is the box centre, which differs from the
/// union centre for a rotated group.
pub fn flip(doc: &Document, res: &Resolved, ids: &[NodeId], axis: Axis) -> Transaction {
    let members = outermost(doc, ids);
    let placed = match members.as_slice() {
        [id] if doc.get(*id).is_some_and(|n| n.pivot().is_some()) => pivot_world(doc, res, *id),
        _ => None,
    };
    let Some(c) = placed.or_else(|| {
        members
            .iter()
            .filter_map(|id| res.world_bounds(*id))
            .reduce(|a, b| a.union(b))
            .map(|b| b.center())
    }) else {
        return Transaction(Vec::new());
    };
    flip_about(doc, res, &members, axis, c)
}

/// Mirror the outermost of `ids` as one arrangement across the line through the
/// world point `about`: [`flip`] with the mirror line given, for a selection
/// whose origin the editor holds.
pub fn flip_about(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    axis: Axis,
    about: Point,
) -> Transaction {
    let members = outermost(doc, ids);
    let c = about.to_vec2();
    let mirror = Affine::translate(c)
        * match axis {
            Axis::X => Affine::FLIP_X,
            Axis::Y => Affine::FLIP_Y,
        }
        * Affine::translate(-c);

    let ops = members
        .into_iter()
        .filter_map(|id| {
            let world = res.world_transform(id)?;
            Some(Operation::SetTransform {
                id,
                transform: try_local_for_world(doc, res, id, mirror * world)?,
            })
        })
        .collect();
    Transaction(ops)
}

/// Which axis a basis mirrors in, after rotating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mirror {
    None,
    X,
    Y,
}

/// The rotation, skew and mirror a transform's 2×2 basis encodes (§5.6).
///
/// Reading a rotation back as `atan2(b, a)` is wrong once a node is mirrored or
/// skewed, and a rebuild from angle alone drops both. The two mirrors are the same
/// reflection 180° apart (`R(θ)·FLIP_Y` is `R(θ+π)·FLIP_X`), so the decomposition
/// reports whichever leaves the smaller angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orientation {
    /// Rotation in radians, in `(-π, π]`.
    pub angle: f64,
    /// Skew in radians, in `(-π/2, π/2)`: how far the y axis leans away from
    /// square with the x axis. SVG/CSS `skewX` semantics (coefficient `tan(skew)`).
    pub skew: f64,
    pub mirror: Mirror,
}

/// A basis split into the part a transform may carry and the part it may not.
///
/// §5.6 keeps scale out of the transform so a layer's size is one number in its
/// geometry; skew has no geometry field, so it lives with rotation and flip.
///
/// An RQ decomposition: every invertible 2×2 factors uniquely as
/// `R(θ)·skew·mirror · diag(sx, sy)`, the scale on the right where the node's own
/// axes can absorb it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basis {
    pub orientation: Orientation,
    /// The residual scale in the node's own axes — always positive, since the
    /// sign of a reflection is carried by [`Orientation::mirror`] instead.
    pub scale: Vec2,
}

/// Below this a basis has no extent to measure an angle or lean against.
const DEGENERATE: f64 = 1e-12;

/// Wrap an angle into `(-π, π]`.
fn wrap_pi(a: f64) -> f64 {
    let t = std::f64::consts::TAU;
    let x = (a + std::f64::consts::PI).rem_euclid(t) - std::f64::consts::PI;
    // `rem_euclid` lands −π at −π; the half-open end is the positive one.
    if x <= -std::f64::consts::PI { x + t } else { x }
}

/// The affine that skews by `radians` about the origin (`skewX`).
pub fn skew_x(radians: f64) -> Affine {
    Affine::new([1.0, 0.0, radians.tan(), 1.0, 0.0, 0.0])
}

/// The affine that skews by `radians` about the origin along the *other* axis
/// (`skewY`) — a point displaced along +y in proportion to its +x.
///
/// Not a second case in the decomposition (a y-lean comes back out as a rotation
/// plus an x-lean plus a scale); a gesture on a vertical edge means this one.
pub fn skew_y(radians: f64) -> Affine {
    Affine::new([1.0, radians.tan(), 0.0, 1.0, 0.0, 0.0])
}

impl Basis {
    /// Split a transform's basis, ignoring its translation.
    ///
    /// Gram–Schmidt: the first column gives the rotation and x scale, and the
    /// second is read in that frame (across the x axis is the y scale, along it
    /// is the lean).
    pub fn of(transform: Affine) -> Self {
        let [a, b, c, d, _, _] = transform.as_coeffs();
        // A reflection is peeled off first, by negating the x column.
        let mirrored = a * d - b * c < 0.0;
        let (a, b) = if mirrored { (-a, -b) } else { (a, b) };

        let sx = a.hypot(b);
        if sx < DEGENERATE {
            // Identity rather than NaN, so a collapsed node still round-trips.
            return Basis {
                orientation: Orientation {
                    angle: 0.0,
                    skew: 0.0,
                    mirror: if mirrored { Mirror::X } else { Mirror::None },
                },
                scale: Vec2::new(0.0, c.hypot(d)),
            };
        }
        let (ux, uy) = (a / sx, b / sx);
        // Square to the x axis: this component is the height, along `u` is lean.
        let (vx, vy) = (-uy, ux);
        let sy = c * vx + d * vy;
        let skew = if sy.abs() < DEGENERATE {
            0.0
        } else {
            ((c * ux + d * uy) / sy).atan()
        };
        let angle = wrap_pi(uy.atan2(ux));

        // With the reflection peeled off, `sy` is positive and needs no sign.
        let orientation = match (mirrored, angle.abs() <= std::f64::consts::FRAC_PI_2) {
            (false, _) => Orientation {
                angle,
                skew,
                mirror: Mirror::None,
            },
            (true, true) => Orientation {
                angle,
                skew,
                mirror: Mirror::X,
            },
            // The far-side reading of the same reflection, which keeps the
            // reported angle small. `R(θ)·K·FLIP_X` is `R(θ+π)·K·FLIP_Y`.
            (true, false) => Orientation {
                angle: wrap_pi(angle - std::f64::consts::PI),
                skew,
                mirror: Mirror::Y,
            },
        };
        Basis {
            orientation,
            scale: Vec2::new(sx, sy),
        }
    }

    /// [`Self::of`] for callers that need the split to **reproduce** the input,
    /// `None` where no return value could.
    ///
    /// `of` is total and lossy; this is partial and exact. A rank-1 basis (such as
    /// `[1, 2, 2, 4]`) has no exact split, and `of` returns a plausible wrong
    /// matrix for it; both of `of`'s degenerate arms are refused, including
    /// `Affine::scale(1e-13)` (`sx = 0` would zero stroke widths under
    /// `Scaling::Photographic`). It reads the `scale` numbers `of` computed so the
    /// guard cannot drift from the arms it guards. Anything reporting a basis
    /// rather than rewriting one still uses [`Self::of`].
    pub fn exact(transform: Affine) -> Option<Self> {
        let basis = Self::of(transform);
        (affine_is_finite(transform)
            && basis.scale.x >= DEGENERATE
            && basis.scale.y.abs() >= DEGENERATE)
            .then_some(basis)
    }
}

impl Orientation {
    /// Read the orientation out of a transform, ignoring its translation and
    /// whatever scale it carries. [`Basis::of`] keeps the scale.
    pub fn of(transform: Affine) -> Self {
        Basis::of(transform).orientation
    }

    /// The basis this describes, with no translation and no scale.
    pub fn to_affine(self) -> Affine {
        let r = Affine::rotate(self.angle) * skew_x(self.skew);
        match self.mirror {
            Mirror::None => r,
            Mirror::X => r * Affine::FLIP_X,
            Mirror::Y => r * Affine::FLIP_Y,
        }
    }
}

/// Where a z-order command moves the selection among its siblings.
///
/// A parent paints its children in list order, so later means nearer the
/// viewer: `Forward` raises the index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZMove {
    Forward,
    Backward,
    Front,
    Back,
}

/// Restack `ids` within each of their parents.
///
/// A selection can span several parents; each is restacked independently.
/// Members that are descendants of other members are dropped.
pub fn z_order(doc: &Document, ids: &[NodeId], mv: ZMove) -> Transaction {
    let mut by_parent: FxHashMap<NodeId, FxHashSet<NodeId>> = FxHashMap::default();
    for id in outermost(doc, ids) {
        if let Some(p) = doc.get(id).and_then(|n| n.parent()) {
            by_parent.entry(p).or_default().insert(id);
        }
    }
    // Sorted: the operation list must replay identically on another replica (§12).
    let mut parents: Vec<NodeId> = by_parent.keys().copied().collect();
    parents.sort();

    let mut ops = Vec::new();
    for parent in parents {
        let Some(node) = doc.get(parent) else {
            continue;
        };
        let current: Vec<NodeId> = node.children().to_vec();
        let desired = restacked(&current, &by_parent[&parent], mv);
        ops.extend(reorder_ops(&current, &desired));
    }
    Transaction(ops)
}

/// `current` with the selected members restacked. Same members, new order.
fn restacked(current: &[NodeId], sel: &FxHashSet<NodeId>, mv: ZMove) -> Vec<NodeId> {
    let (mut picked, mut rest): (Vec<NodeId>, Vec<NodeId>) =
        current.iter().partition(|c| sel.contains(c));
    match mv {
        ZMove::Front => {
            rest.extend(picked);
            rest
        }
        ZMove::Back => {
            picked.extend(rest);
            picked
        }
        // One step trades places with the nearest unselected neighbour; walking
        // from the far end keeps a run of selected layers together.
        ZMove::Forward => {
            let mut out = current.to_vec();
            for i in (0..out.len().saturating_sub(1)).rev() {
                if sel.contains(&out[i]) && !sel.contains(&out[i + 1]) {
                    out.swap(i, i + 1);
                }
            }
            out
        }
        ZMove::Backward => {
            let mut out = current.to_vec();
            for i in 1..out.len() {
                if sel.contains(&out[i]) && !sel.contains(&out[i - 1]) {
                    out.swap(i, i - 1);
                }
            }
            out
        }
    }
}

/// The `Reorder` ops that turn `current` into `desired` (same members), each
/// computed against the order the previous ops leave behind.
fn reorder_ops(current: &[NodeId], desired: &[NodeId]) -> Vec<Operation> {
    let mut list = current.to_vec();
    let mut ops = Vec::new();
    for (slot, want) in desired.iter().enumerate() {
        if list.get(slot) == Some(want) {
            continue;
        }
        let from = list
            .iter()
            .position(|c| c == want)
            .expect("desired holds the same members as current");
        list.remove(from);
        list.insert(slot, *want);
        ops.push(Operation::Reorder {
            id: *want,
            index: slot,
        });
    }
    ops
}

/// Push the `SetTransform` that shifts `id` by a world-space `delta`, skipping
/// no-ops so an align that changes nothing is an empty transaction.
pub(crate) fn push_offset(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    delta: Vec2,
    ops: &mut Vec<Operation>,
) {
    if delta.hypot() < 1e-9 {
        return;
    }
    // A member under a flattened parent stays; the rest still move.
    let Some(transform) = res
        .world_transform(id)
        .and_then(|world| try_local_for_world(doc, res, id, Affine::translate(delta) * world))
    else {
        return;
    };
    ops.push(Operation::SetTransform { id, transform });
}
