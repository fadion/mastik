//! A page with one turned, moved frame that paths are drawn into in world space,
//! the oracle's reading of a path by its fill rule, a seeded number source, and
//! a line's chords across a fill: what the knife, shape builder, blend, repeat
//! and image suites build their cases from.

use super::Fill;
use mastik_core::kurbo::{Affine, BezPath, Point, Size};
use mastik_core::{
    Document, FillRule, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
};

/// The frame's world transform.
pub fn frame_space() -> Affine {
    Affine::translate((50.0, 30.0)) * Affine::rotate(0.3)
}

/// A page holding one turned, moved frame, which paths are drawn into in world
/// space.
pub struct Scene {
    pub doc: Document,
    pub ids: IdSource,
    pub page: NodeId,
    pub frame: NodeId,
}

impl Scene {
    pub fn new() -> Self {
        let mut ids = IdSource::new(0x4C);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let page = doc.first_page();
        let frame = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(800.0, 600.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(frame_space()),
            name: None,
        }]))
        .expect("the frame");
        Self {
            doc,
            ids,
            page,
            frame,
        }
    }

    /// A path in the frame drawing the world outline `world`, filled by `rule`.
    pub fn path(&mut self, world: &BezPath, rule: FillRule) -> NodeId {
        let id = self.ids.mint();
        let index = self.doc.get(self.frame).unwrap().children().len();
        self.doc
            .apply(&Transaction(vec![
                Operation::CreateNode {
                    id,
                    parent: self.frame,
                    index,
                    kind: NodeKind::Path {
                        path: frame_space().inverse() * world.clone(),
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: Default::default(),
                    },
                    transform: None,
                    name: Some("Shape".into()),
                },
                Operation::SetFillRule { id, rule },
            ]))
            .expect("the path");
        id
    }

    /// The frame's children, each as its world outline and fill rule.
    pub fn layers(&self) -> Vec<(NodeId, BezPath, FillRule)> {
        let res = Resolved::rebuild(&self.doc);
        self.doc
            .get(self.frame)
            .unwrap()
            .children()
            .iter()
            .map(|&id| {
                let outline =
                    res.world_transform(id).unwrap() * res.local_path(&self.doc, id).unwrap();
                (id, outline, self.doc.get(id).unwrap().fill_rule())
            })
            .collect()
    }
}

/// The oracle's reading of `outline` filled by `rule`.
pub fn fill_of(outline: &BezPath, rule: FillRule) -> Fill {
    Fill::new(outline).even_odd(rule == FillRule::EvenOdd)
}

/// A deterministic source of numbers in [0, 1), for the seeded cases.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The points of `trail` every half unit along it.
pub fn walk(trail: &[Point]) -> Vec<Point> {
    let mut out = Vec::new();
    for w in trail.windows(2) {
        let steps = ((w[1] - w[0]).hypot() / 0.5).ceil().max(1.0) as usize;
        out.extend((0..steps).map(|k| w[0].lerp(w[1], k as f64 / steps as f64)));
    }
    out.extend(trail.last());
    out
}

/// The chords of `trail` across the fill `inside` reads, each as its points along
/// the line inside the fill: a run inside it with the line outside it just before
/// and just after.
pub fn chords(trail: &[Point], inside: impl Fn(Point) -> Option<bool>) -> Vec<Vec<Point>> {
    let (mut out, mut run, mut entered) = (Vec::new(), Vec::new(), false);
    for p in walk(trail) {
        match inside(p) {
            Some(false) => {
                if entered && !run.is_empty() {
                    out.push(std::mem::take(&mut run));
                }
                run.clear();
                entered = true;
            }
            Some(true) if entered => run.push(p),
            _ => {}
        }
    }
    out
}
