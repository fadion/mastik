//! A clip member's outline, made to clip under the model's shape mask what SVG
//! clips under the member's `clip-rule`.
//!
//! A shape mask reads its members' outlines non-zero and drops a subpath whose signed
//! area is nothing, so an even-odd member becomes the faces even-odd fills, and a
//! subpath that crosses itself into cancelling halves is split at its crossings.

use super::*;
use crate::boolean;
use kurbo::Shape;

/// The work one import may spend reading clip outlines, in box comparisons (a few
/// nanoseconds each), before the rest keep their own outline and are reported.
///
/// The planar arrangement grows faster than the square of its segments, and a few
/// kilobytes of crossing bars would hold the importer for minutes.
const MAX_CLIP_WORK: usize = 100_000_000;

/// What an arrangement costs, in box comparisons, for each pair of its segments, and
/// for each pair of the crossings they may make. Two dozen bars crossing two dozen
/// others just fit the budget.
const ARRANGE_SEGMENTS: usize = 100;
const ARRANGE_CROSSINGS: usize = 15;

/// The least area, in square units, that counts as enclosing anything.
const NO_AREA: f64 = 1e-9;

/// How one clip member reads.
#[derive(Clone)]
pub(super) struct ClipOutline {
    /// The outline to clip with, where it is not the member's own.
    pub(super) kind: Option<NodeKind>,
    /// Whether the member encloses any area.
    pub(super) ink: bool,
    /// False when the work ran out, so the member keeps its own outline though its
    /// rule may fill other faces.
    pub(super) exact: bool,
}

/// The clip members read so far, each kept by its element so that a clip many
/// elements name is worked out once.
#[derive(Default)]
pub(super) struct ClipOutlines {
    spent: usize,
    read: rustc_hash::FxHashMap<roxmltree::NodeId, (NodeKind, FillRule, ClipOutline)>,
}

impl ClipOutlines {
    /// How `kind`, built from element `el`, clips under `rule`.
    pub(super) fn read(
        &mut self,
        el: roxmltree::NodeId,
        kind: &NodeKind,
        rule: FillRule,
    ) -> ClipOutline {
        // The kind is compared too: a percentage length gives one element another
        // outline in another viewport.
        if let Some((k, r, out)) = self.read.get(&el)
            && *r == rule
            && k == kind
        {
            return out.clone();
        }
        let out = self.outline(kind, rule);
        self.read.insert(el, (kind.clone(), rule, out.clone()));
        out
    }

    /// Spend `work`; false, and nothing spent, when that is past the budget.
    fn spend(&mut self, work: usize) -> bool {
        let total = self.spent.saturating_add(work);
        if total > MAX_CLIP_WORK {
            return false;
        }
        self.spent = total;
        true
    }

    fn outline(&mut self, kind: &NodeKind, rule: FillRule) -> ClipOutline {
        let own = |ink, exact| ClipOutline {
            kind: None,
            ink,
            exact,
        };
        let NodeKind::Path { path, .. } = kind else {
            let ink = crate::geometry::local_path(kind).is_some_and(|p| encloses(&p));
            return own(ink, true);
        };
        // Each subpath split at its own crossings: always under even-odd, and under
        // non-zero only where its halves cancel.
        let mut loops = Vec::new();
        let mut split = false;
        for sub in crate::geometry::subpaths(path) {
            if rule == FillRule::NonZero && encloses(&sub) {
                loops.push(sub);
                continue;
            }
            if !self.may_untangle(&sub) {
                // Whether it encloses anything is not known; hiding it would lose art.
                return own(true, false);
            }
            let parts = crate::geometry::subpaths(&boolean::untangled(&sub));
            split |= parts.len() > 1;
            loops.extend(parts.into_iter().filter(encloses));
        }
        let ink = !loops.is_empty();
        if rule == FillRule::NonZero {
            return ClipOutline {
                kind: split.then(|| path_of(&loops)),
                ink,
                exact: true,
            };
        }
        let Some(groups) = self.overlapping(&loops) else {
            return own(ink, false);
        };
        let (mut out, mut changed) = (Vec::new(), false);
        for group in groups {
            // A loop on its own fills alike under both rules.
            if let [one] = group[..] {
                out.push(loops[one].clone());
                continue;
            }
            let members: Vec<BezPath> = group.iter().map(|&i| loops[i].clone()).collect();
            if !self.may_arrange(&members) {
                return own(ink, false);
            }
            match even_odd_faces(&members) {
                Some(Faces::Alike) => out.extend(members),
                Some(Faces::Kept(kept)) => {
                    changed = true;
                    out.extend(kept);
                }
                None => return own(ink, false),
            }
        }
        ClipOutline {
            ink: !out.is_empty(),
            kind: (changed && !out.is_empty()).then(|| path_of(&out)),
            exact: true,
        }
    }

    /// Spend what splitting `sub` at its own crossings may cost: every pair of its
    /// segments is compared, and every crossing found is looked up among the rest.
    fn may_untangle(&mut self, sub: &BezPath) -> bool {
        let boxes: Vec<kurbo::Rect> = sub.segments().map(|s| s.bounding_box()).collect();
        let n = boxes.len();
        let mut crossings = 0usize;
        // Neighbours meet at their shared end, which is no crossing.
        self.spend(n.saturating_mul(n))
            && self.meeting(&boxes, |i, j| {
                let apart = i.abs_diff(j);
                crossings += usize::from(apart > 1 && apart + 1 < n);
            })
            && self.spend(crossings.saturating_mul(crossings) / 8)
    }

    /// Spend what cutting `loops` into the faces between them may cost.
    fn may_arrange(&mut self, loops: &[BezPath]) -> bool {
        let of: Vec<(usize, kurbo::Rect)> = loops
            .iter()
            .enumerate()
            .flat_map(|(i, l)| l.segments().map(move |s| (i, s.bounding_box())))
            .collect();
        let boxes: Vec<kurbo::Rect> = of.iter().map(|(_, b)| *b).collect();
        let square = |n: usize, by: usize| n.saturating_mul(n).saturating_mul(by);
        let mut crossings = 0usize;
        self.spend(square(boxes.len(), ARRANGE_SEGMENTS))
            && self.meeting(&boxes, |i, j| crossings += usize::from(of[i].0 != of[j].0))
            && self.spend(square(crossings, ARRANGE_CROSSINGS))
    }

    /// Call `met` with each pair of `boxes` that overlap, in a sweep along x; false
    /// when the budget runs out.
    fn meeting(&mut self, boxes: &[kurbo::Rect], mut met: impl FnMut(usize, usize)) -> bool {
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by(|a, b| boxes[*a].x0.total_cmp(&boxes[*b].x0));
        let mut open: Vec<usize> = Vec::new();
        for i in order {
            if !self.spend(open.len() + 1) {
                return false;
            }
            let b = boxes[i];
            open.retain(|&j| boxes[j].x1 > b.x0);
            for &j in &open {
                if boxes[j].y0 < b.y1 && b.y0 < boxes[j].y1 {
                    met(i, j);
                }
            }
            open.push(i);
        }
        true
    }

    /// `loops` by index, grouped so that boxes in different groups do not overlap;
    /// `None` when the budget runs out.
    fn overlapping(&mut self, loops: &[BezPath]) -> Option<Vec<Vec<usize>>> {
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        let boxes: Vec<kurbo::Rect> = loops.iter().map(Shape::bounding_box).collect();
        let mut parent: Vec<usize> = (0..loops.len()).collect();
        if !self.meeting(&boxes, |i, j| {
            let (from, to) = (root(&mut parent, i), root(&mut parent, j));
            parent[from] = to;
        }) {
            return None;
        }
        let mut at = rustc_hash::FxHashMap::default();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for i in 0..loops.len() {
            let g = *at.entry(root(&mut parent, i)).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[g].push(i);
        }
        Some(groups)
    }
}

/// What even-odd keeps of some overlapping loops.
enum Faces {
    /// All that non-zero fills.
    Alike,
    /// Less: the outline of the faces it keeps, or none where it keeps nothing.
    Kept(Option<BezPath>),
}

/// The faces even-odd fills among `loops`, none of which crosses itself; `None` when
/// the arithmetic gave up.
fn even_odd_faces(loops: &[BezPath]) -> Option<Faces> {
    let whole = joined(loops);
    let (mut kept, mut dropped) = (Vec::new(), false);
    for face in boolean::regions(loops)? {
        let Some(p) = boolean::point_inside(&face.path) else {
            continue;
        };
        match FillRule::EvenOdd.contains(&whole, p) {
            true => kept.push(face.path),
            false => dropped |= FillRule::NonZero.contains(&whole, p),
        }
    }
    Some(match (dropped, kept.is_empty()) {
        (false, _) => Faces::Alike,
        (true, true) => Faces::Kept(None),
        (true, false) => Faces::Kept(Some(boolean::evaluate(crate::node::BoolOp::Union, &kept)?)),
    })
}

/// Whether `path`'s signed area is more than nothing.
fn encloses(path: &BezPath) -> bool {
    path.area().abs() > NO_AREA
}

/// `loops` as the subpaths of one path.
fn joined(loops: &[BezPath]) -> BezPath {
    BezPath::from_vec(loops.iter().flat_map(|l| l.iter()).collect())
}

/// `loops` as one path layer.
fn path_of(loops: &[BezPath]) -> NodeKind {
    NodeKind::Path {
        path: joined(loops),
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: crate::symmetry::PathMirror::NONE,
    }
}
