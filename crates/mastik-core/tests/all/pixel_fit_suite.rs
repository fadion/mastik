//! *Pixel-fit* (`pixel_fit::fit_on`) over the catalogue's shapes as paths, box
//! shapes, lines and seeded random outlines, placed off the grid, quarter-turned and
//! flipped, onto world units and onto icon-size pixel grids. Each result is checked
//! against what a fit promises rather than a stored answer: corners land on the
//! grid, a smooth anchor on a level or upright tangent lands across it, handles ride
//! along, no point moves more than half a unit, nothing collapses, a box's edges land
//! on whole units at least one apart, a turned layer is left alone, and a second fit
//! moves nothing.

use crate::common;
use mastik_core::edit::{PenSubpath, path_subpaths};
use mastik_core::kurbo::{Affine, BezPath, Point, Rect, Shape, Size};
use mastik_core::pixel_fit::fit_on;
use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction};

/// How far off a whole unit a fitted coordinate may be, in grid units.
const EPS: f64 = 1e-6;

/// A deterministic generator, so a failure names a seed that reproduces it.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

fn path_kind(path: BezPath) -> NodeKind {
    NodeKind::Path {
        path,
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: mastik_core::symmetry::PathMirror::NONE,
    }
}

/// The layers: every catalogue shape and open path as a pen path, the box kinds
/// at fractional sizes, lines, and seeded random polygons and curves.
fn layers() -> Vec<(String, NodeKind)> {
    let mut v: Vec<(String, NodeKind)> = Vec::new();
    for (name, p) in common::closed_shapes()
        .into_iter()
        .chain(common::open_paths())
    {
        v.push((name.to_string(), path_kind(p)));
    }
    let size = |w, h| Size::new(w, h);
    v.extend([
        (
            "rect".to_string(),
            NodeKind::Rect {
                size: size(37.4, 18.6),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
        ),
        (
            "hairline rect".to_string(),
            NodeKind::Rect {
                size: size(0.3, 12.7),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
        ),
        (
            "ellipse".to_string(),
            NodeKind::Ellipse {
                size: size(21.5, 33.2),
                arc: Default::default(),
            },
        ),
        (
            "polygon".to_string(),
            NodeKind::Polygon {
                size: size(40.7, 35.1),
                sides: 6,
                corner_radius: 0.0,
                corner_smoothing: 0.0,
            },
        ),
        (
            "star".to_string(),
            NodeKind::Star {
                size: size(25.3, 24.9),
                points: 5,
                inner_ratio: 0.45,
                corner_radius: 0.0,
                corner_smoothing: 0.0,
            },
        ),
        (
            "line".to_string(),
            NodeKind::Line {
                end: Point::new(31.3, 12.8),
            },
        ),
        (
            "short line".to_string(),
            NodeKind::Line {
                end: Point::new(0.2, 0.1),
            },
        ),
    ]);
    // Shapes every corner of which snaps onto one point or one line: left as drawn.
    v.push((
        "speck triangle".to_string(),
        path_kind(common::polygon(&[(0.1, 0.1), (0.4, 0.2), (0.2, 0.45)])),
    ));
    v.push((
        "sub-unit sliver".to_string(),
        path_kind(common::polygon(&[(0.1, 0.1), (5.2, 0.2), (2.6, 0.35)])),
    ));
    let mut rng = Lcg(0x91C5);
    for k in 0..16 {
        let n = 3 + (rng.next() * 7.0) as usize;
        // The last few are small enough to collapse onto the 16 px grid.
        let reach = if k < 12 { (3.0, 20.0) } else { (0.5, 3.0) };
        let mut p = BezPath::new();
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            let r = rng.range(reach.0, reach.1);
            let q = Point::new(r * a.cos(), r * a.sin());
            if i == 0 { p.move_to(q) } else { p.line_to(q) }
        }
        p.close_path();
        v.push((format!("seeded polygon {k}"), path_kind(p)));
    }
    for k in 0..8 {
        let mut p = BezPath::new();
        let mut at = Point::new(rng.range(-5.0, 5.0), rng.range(-5.0, 5.0));
        p.move_to(at);
        for _ in 0..4 {
            let c1 = at + (rng.range(-15.0, 15.0), rng.range(-15.0, 15.0));
            let to = at + (rng.range(-20.0, 20.0), rng.range(-20.0, 20.0));
            let c2 = to + (rng.range(-15.0, 15.0), rng.range(-15.0, 15.0));
            p.curve_to(c1, c2, to);
            at = to;
        }
        v.push((format!("seeded curve {k}"), path_kind(p)));
    }
    v
}

/// Where a layer sits: off the grid, quarter-turned, flipped, and turned by an
/// angle no fit can line up, which is skipped.
fn placements() -> Vec<(&'static str, Affine)> {
    vec![
        ("off the grid", Affine::translate((10.37, 20.61))),
        (
            "quarter-turned",
            Affine::translate((40.73, -3.18)) * Affine::rotate(std::f64::consts::FRAC_PI_2),
        ),
        ("flipped", Affine::translate((-7.42, 5.55)) * Affine::FLIP_X),
        (
            "turned 20°",
            Affine::translate((3.3, 3.3)) * Affine::rotate(20f64.to_radians()),
        ),
    ]
}

/// The grids fitted onto: world units, and two icon sizes' pixels.
fn grids() -> Vec<(&'static str, Affine)> {
    vec![
        ("world units", Affine::IDENTITY),
        ("24 px", Affine::scale(0.24)),
        (
            "16 px, offset",
            Affine::scale(16.0 / 90.0) * Affine::translate((-5.3, 7.1)),
        ),
    ]
}

fn on_grid(v: f64) -> bool {
    (v - v.round()).abs() < EPS
}

/// `id`'s world subpaths mapped onto `grid`.
fn grid_subpaths(doc: &Document, res: &Resolved, id: NodeId, grid: Affine) -> Vec<PenSubpath> {
    let (_, mut subs) = path_subpaths(doc, res, id).expect("a path");
    for s in &mut subs {
        for a in &mut s.anchors {
            a.at = grid * a.at;
            a.out = grid * a.out.to_point() - grid * Point::ZERO;
            a.back = grid * a.back.to_point() - grid * Point::ZERO;
        }
    }
    subs
}

fn area(s: &PenSubpath) -> f64 {
    mastik_core::edit::pen_path(std::slice::from_ref(s))
        .area()
        .abs()
}

/// Whether the anchor's handles leave it smooth, as the fit reads one: both there,
/// collinear and opposed.
fn smooth(a: &mastik_core::edit::PenAnchor) -> bool {
    let (o, b) = (a.out, a.back);
    o.hypot() > 1e-6
        && b.hypot() > 1e-6
        && o.cross(b).abs() < 1e-6 * o.hypot() * b.hypot()
        && o.dot(b) < 0.0
}

/// Everything wrong with a fitted path's anchors.
fn check_path(was: &[PenSubpath], now: &[PenSubpath]) -> Vec<String> {
    let mut out = Vec::new();
    if was.len() != now.len() {
        return vec![format!("{} subpaths from {}", now.len(), was.len())];
    }
    for (s, (w, n)) in was.iter().zip(now).enumerate() {
        if w.anchors.len() != n.anchors.len() || w.closed != n.closed {
            out.push(format!("subpath {s} changed its anchors or closure"));
            continue;
        }
        let untouched = w.anchors.iter().zip(&n.anchors).all(|(a, b)| a.at == b.at);
        // A subpath fitting would collapse is left as it was; the oracle snaps its
        // corners itself to see that it would.
        if untouched && w.closed {
            let mut snapped = w.clone();
            for a in &mut snapped.anchors {
                if !smooth(a) {
                    a.at = Point::new(a.at.x.round(), a.at.y.round());
                }
            }
            if area(&snapped) <= 1e-6 {
                continue;
            }
        }
        if w.closed && area(w) > 1e-6 && area(n) <= 1e-6 {
            out.push(format!("subpath {s} collapsed"));
        }
        for (k, (a, b)) in w.anchors.iter().zip(&n.anchors).enumerate() {
            let d = b.at - a.at;
            if d.x.abs() > 0.5 + EPS || d.y.abs() > 0.5 + EPS {
                out.push(format!(
                    "anchor {s}.{k} moved ({:.3}, {:.3}), more than half a unit",
                    d.x, d.y
                ));
            }
            if (b.out - a.out).hypot() > EPS || (b.back - a.back).hypot() > EPS {
                out.push(format!("anchor {s}.{k}'s handles changed"));
            }
            let (fit_x, fit_y) = match smooth(a) {
                false => (true, true),
                true => {
                    let t = a.out.normalize();
                    (t.x.abs() < 1e-6, t.y.abs() < 1e-6)
                }
            };
            if (fit_x && !on_grid(b.at.x)) || (fit_y && !on_grid(b.at.y)) {
                out.push(format!(
                    "anchor {s}.{k} is off the grid at ({:.4}, {:.4})",
                    b.at.x, b.at.y
                ));
            }
            if (!fit_x && d.x.abs() > EPS) || (!fit_y && d.y.abs() > EPS) {
                out.push(format!(
                    "smooth anchor {s}.{k} moved along its tangent by ({:.4}, {:.4})",
                    d.x, d.y
                ));
            }
        }
    }
    out
}

/// Everything wrong with a fitted box: `was` and `now` its box on the grid.
fn check_box(was: Rect, now: Rect) -> Vec<String> {
    let mut out = Vec::new();
    for v in [now.x0, now.y0, now.x1, now.y1] {
        if !on_grid(v) {
            out.push(format!("the box's edge {v:.4} is off the grid"));
        }
    }
    // A sub-unit side takes the unit its middle is in, which can move an edge further.
    let axis = |lo0: f64, hi0: f64, lo1: f64, hi1: f64, name: &str| {
        let mut out = Vec::new();
        if hi0 - lo0 >= 1.0 && ((lo1 - lo0).abs() > 0.5 + EPS || (hi1 - hi0).abs() > 0.5 + EPS) {
            out.push(format!(
                "the box's {name} edges moved from {lo0:.3}..{hi0:.3} to {lo1:.3}..{hi1:.3}"
            ));
        }
        if hi0 - lo0 > EPS && hi1 - lo1 < 1.0 - EPS {
            out.push(format!(
                "the box's {name} extent shrank to {:.4}",
                hi1 - lo1
            ));
        }
        out
    };
    out.extend(axis(was.x0, was.x1, now.x0, now.x1, "x"));
    out.extend(axis(was.y0, was.y1, now.y0, now.y1, "y"));
    out
}

struct Case {
    kind: NodeKind,
    at: Affine,
    grid: Affine,
}

fn cases() -> Vec<(String, Case)> {
    let mut v = Vec::new();
    for (ln, kind) in layers() {
        for (pn, at) in placements() {
            for (gn, grid) in grids() {
                v.push((
                    format!("{ln}, {pn}, onto {gn}"),
                    Case {
                        kind: kind.clone(),
                        at,
                        grid,
                    },
                ));
            }
        }
    }
    v
}

fn doc_with(kind: &NodeKind, at: Affine) -> (Document, NodeId) {
    let mut ids = IdSource::new(0xF17);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let id = ids.mint();
    doc.apply(&Transaction(vec![Operation::CreateNode {
        id,
        parent: root,
        index: 0,
        kind: kind.clone(),
        transform: Some(at),
        name: None,
    }]))
    .expect("the layer");
    (doc, id)
}

fn grid_box(doc: &Document, res: &Resolved, id: NodeId, grid: Affine) -> Rect {
    let local = mastik_core::query::local_box(doc, res, id).expect("a box");
    (grid * res.world_transform(id).unwrap()).transform_rect_bbox(local)
}

fn line_ends(doc: &Document, res: &Resolved, id: NodeId, grid: Affine) -> (Point, Point) {
    let (a, b) = mastik_core::edit::line_ends_world(doc, res, id).expect("a line");
    (grid * a, grid * b)
}

fn fit_case(c: &Case) -> Vec<String> {
    let (doc, id) = doc_with(&c.kind, c.at);
    let res = Resolved::rebuild(&doc);
    let (tx, fitted) = fit_on(&doc, &res, &[id], c.grid);
    let mut out = Vec::new();
    if tx.0.is_empty() != (fitted.moved == 0) {
        out.push(format!(
            "{} ops written for {} points moved",
            tx.0.len(),
            fitted.moved
        ));
    }
    let mut after = doc.clone();
    if let Err(e) = after.apply(&tx) {
        return vec![format!("the fit was refused: {e:?}")];
    }
    let ra = Resolved::rebuild(&after);
    let [_, b, c_, _, _, _] = c.at.as_coeffs();
    let square = b.abs() < 1e-9 && c_.abs() < 1e-9 || (b.abs() - 1.0).abs() < 1e-9;
    if !square {
        if !tx.0.is_empty() || fitted.turned != 1 {
            out.push(format!(
                "a turned layer was fitted ({} ops) or not counted ({})",
                tx.0.len(),
                fitted.turned
            ));
        }
        return out;
    }
    if std::mem::discriminant(after.get(id).unwrap().kind()) != std::mem::discriminant(&c.kind) {
        out.push("the layer changed its kind".to_string());
    }
    match &c.kind {
        NodeKind::Path { .. } => out.extend(check_path(
            &grid_subpaths(&doc, &res, id, c.grid),
            &grid_subpaths(&after, &ra, id, c.grid),
        )),
        NodeKind::Line { .. } => {
            let (a0, b0) = line_ends(&doc, &res, id, c.grid);
            let (a1, b1) = line_ends(&after, &ra, id, c.grid);
            for (p, q) in [(a0, a1), (b0, b1)] {
                if !on_grid(q.x) || !on_grid(q.y) {
                    out.push(format!(
                        "an end is off the grid at ({:.4}, {:.4})",
                        q.x, q.y
                    ));
                }
                // A sub-unit line keeps a unit rather than vanishing.
                let d = q - p;
                if (b0 - a0).hypot() >= 1.0 && (d.x.abs() > 0.5 + EPS || d.y.abs() > 0.5 + EPS) {
                    out.push(format!("an end moved ({:.3}, {:.3})", d.x, d.y));
                }
            }
            if (b1 - a1).hypot() < 1.0 - EPS {
                out.push("the line collapsed".to_string());
            }
        }
        _ => out.extend(check_box(
            grid_box(&doc, &res, id, c.grid),
            grid_box(&after, &ra, id, c.grid),
        )),
    }
    // Idempotence: a second fit moves nothing.
    let (again, refit) = fit_on(&after, &ra, &[id], c.grid);
    if !again.0.is_empty() || refit.moved != 0 {
        out.push(format!(
            "a second fit moved {} points ({} ops)",
            refit.moved,
            again.0.len()
        ));
    }
    out
}

/// Every layer fitted onto every grid keeps the fit's promises.
#[test]
fn pixel_fit_keeps_its_promises() {
    common::run_all(&cases(), fit_case);
}
