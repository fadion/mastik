//! The shape builder's arrangement (`shape_builder::arrange`) and *Divide* over a
//! catalogue of source sets, some with open paths cutting them; every result
//! checked against what they promise rather than a stored answer:
//!
//! - the faces partition the union of the sources' fills, by the oracle in
//!   `common`: no gap, no overlap, nothing outside;
//! - each face lies wholly inside one fixed set of the sources, the set it says
//!   covers it, each source read by its own fill rule;
//! - an open path cuts the faces it crosses and fills none: no face spans one of
//!   its chords;
//! - a refusal for no overlap comes only where no two sources fill one place and
//!   nothing cuts;
//! - *Divide* makes one path per face and nothing moves on screen: every point
//!   shows the paint of the topmost source over it, before and after.

use crate::common::scene::{Rng, Scene, chords, fill_of};
use crate::common::{self, Fill, circle, polygon};
use mastik_core::kurbo::{self, Affine, BezPath, Point, Rect, Shape};
use mastik_core::peniko::Color;
use mastik_core::shape_builder::{self, Refusal};
use mastik_core::{
    Brush, FillRule, NodeId, Operation, Resolved, Transaction, item::keyed_by_position,
};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> BezPath {
    Rect::new(x0, y0, x1, y1).to_path(0.1)
}

fn path(d: &str) -> BezPath {
    BezPath::from_svg(d).unwrap()
}

/// A set: its closed sources, each with its fill rule, bottom first, and the
/// open paths cutting them.
struct Set {
    sources: Vec<(BezPath, FillRule)>,
    cutters: Vec<BezPath>,
}

fn non_zero(paths: Vec<BezPath>) -> Vec<(BezPath, FillRule)> {
    paths.into_iter().map(|p| (p, FillRule::NonZero)).collect()
}

/// The source sets.
fn sets() -> Vec<(String, Set)> {
    let shapes: std::collections::HashMap<_, _> = common::closed_shapes().into_iter().collect();
    let shape = |n: &str| shapes[n].clone();
    let plain = |name: &str, paths: Vec<BezPath>| {
        (
            name.to_string(),
            Set {
                sources: non_zero(paths),
                cutters: Vec::new(),
            },
        )
    };
    let cut = |name: &str, paths: Vec<(BezPath, FillRule)>, cutters: Vec<BezPath>| {
        (
            name.to_string(),
            Set {
                sources: paths,
                cutters,
            },
        )
    };
    let mut overlapping = rect(0.0, 0.0, 100.0, 100.0);
    overlapping.extend(rect(50.0, 50.0, 150.0, 150.0).iter());
    let mut nested = rect(0.0, 0.0, 100.0, 100.0);
    nested.extend(rect(30.0, 30.0, 70.0, 70.0).iter());
    let at = |k: usize| {
        let a = k as f64 / 10.0 * std::f64::consts::TAU - std::f64::consts::TAU / 4.0;
        (100.0 * a.cos(), 100.0 * a.sin())
    };
    let pentagram = polygon(&(0..5).map(|k| at(4 * k)).collect::<Vec<_>>());
    let eights =
        path("M0,50 C0,-10 100,110 100,50 C100,-10 0,110 0,50 Z M150,0 C330,120 70,120 250,0 Z");
    let mut out = vec![
        plain(
            "venn",
            vec![
                circle((0.0, 0.0), 78.0),
                circle((100.0, 0.0), 78.0),
                circle((50.0, 82.0), 78.0),
            ],
        ),
        plain(
            "circle over square",
            vec![rect(0.0, 0.0, 100.0, 100.0), circle((100.0, 50.0), 40.0)],
        ),
        plain(
            "part of a side",
            vec![rect(0.0, 0.0, 60.0, 60.0), rect(60.0, 20.0, 120.0, 90.0)],
        ),
        plain(
            "turned, overlapping",
            vec![
                Affine::rotate(0.6) * rect(0.0, 0.0, 60.0, 60.0),
                Affine::rotate(0.6) * rect(40.0, 20.0, 120.0, 90.0),
            ],
        ),
        plain(
            "inside, sharing a side",
            vec![rect(0.0, 0.0, 100.0, 100.0), rect(0.0, 30.0, 40.0, 70.0)],
        ),
        plain(
            "circle inside square",
            vec![rect(0.0, 0.0, 100.0, 100.0), circle((50.0, 50.0), 30.0)],
        ),
        plain(
            "identical squares",
            vec![rect(0.0, 0.0, 80.0, 80.0), rect(0.0, 0.0, 80.0, 80.0)],
        ),
        plain(
            "ring and circle",
            vec![shape("donut"), circle((60.0, 0.0), 50.0)],
        ),
        plain("star and pentagon", vec![shape("star"), shape("pentagon")]),
        plain("C and circle", vec![shape("C"), circle((60.0, 0.0), 45.0)]),
        plain(
            "blob and ellipse",
            vec![
                shape("blob"),
                Affine::translate((150.0, 60.0)) * shape("ellipse"),
            ],
        ),
        plain(
            "comb and bar",
            vec![shape("comb"), rect(-10.0, 30.0, 110.0, 50.0)],
        ),
        plain(
            "squares in a row",
            vec![
                rect(0.0, 0.0, 40.0, 40.0),
                rect(40.0, 0.0, 80.0, 40.0),
                rect(80.0, 0.0, 120.0, 40.0),
                rect(20.0, 20.0, 100.0, 60.0),
            ],
        ),
        plain(
            "triangles sharing an edge",
            vec![
                polygon(&[(0.0, 0.0), (100.0, 0.0), (50.0, 80.0)]),
                polygon(&[(0.0, 0.0), (50.0, -80.0), (100.0, 0.0)]),
            ],
        ),
        plain(
            "disjoint",
            vec![circle((0.0, 0.0), 30.0), circle((100.0, 0.0), 30.0)],
        ),
        cut(
            "even-odd squares and a circle",
            vec![
                (overlapping, FillRule::EvenOdd),
                (circle((75.0, 75.0), 40.0), FillRule::NonZero),
            ],
            Vec::new(),
        ),
        cut(
            "nested non-zero and a circle",
            vec![
                (nested.clone(), FillRule::NonZero),
                (circle((100.0, 50.0), 35.0), FillRule::NonZero),
            ],
            Vec::new(),
        ),
        cut(
            "nested even-odd and a circle",
            vec![
                (nested, FillRule::EvenOdd),
                (circle((50.0, 50.0), 30.0), FillRule::NonZero),
            ],
            Vec::new(),
        ),
        // Sources that cross themselves.
        cut(
            "pentagram and a circle",
            vec![
                (pentagram.clone(), FillRule::NonZero),
                (circle((0.0, -100.0), 60.0), FillRule::NonZero),
            ],
            Vec::new(),
        ),
        cut(
            "pentagram even-odd and a circle",
            vec![
                (pentagram.clone(), FillRule::EvenOdd),
                (circle((0.0, -100.0), 60.0), FillRule::NonZero),
            ],
            Vec::new(),
        ),
        cut(
            "a line across a pentagram",
            vec![(pentagram, FillRule::NonZero)],
            vec![path("M-150,13 L150,-22")],
        ),
        plain(
            "bowtie and a circle",
            vec![
                polygon(&[(0.0, 0.0), (100.0, 60.0), (100.0, 0.0), (0.0, 60.0)]),
                circle((50.0, 30.0), 20.0),
            ],
        ),
        plain(
            "curved eights and a square",
            vec![eights.clone(), rect(60.0, 20.0, 180.0, 60.0)],
        ),
        cut(
            "curved eights even-odd and a square",
            vec![
                (eights, FillRule::EvenOdd),
                (rect(60.0, 20.0, 180.0, 60.0), FillRule::NonZero),
            ],
            Vec::new(),
        ),
        cut(
            "a line across a circle",
            non_zero(vec![circle((0.0, 0.0), 60.0)]),
            vec![path("M-80,7 L80,-11")],
        ),
        cut(
            "a zigzag across a ring",
            non_zero(vec![shape("donut")]),
            vec![path("M-120,-20 L-60,40 L0,-40 L60,40 L120,-20")],
        ),
        cut(
            "an s-curve across the venn",
            non_zero(vec![circle((0.0, 0.0), 78.0), circle((100.0, 0.0), 78.0)]),
            vec![path("M-100,-20 C0,-160 100,140 200,10")],
        ),
        cut(
            "two lines across a square",
            non_zero(vec![rect(0.0, 0.0, 100.0, 100.0)]),
            vec![path("M-10,30 L110,40"), path("M60,-10 L50,110")],
        ),
        cut(
            "a line ending inside",
            non_zero(vec![circle((0.0, 0.0), 60.0), circle((70.0, 0.0), 50.0)]),
            vec![path("M-90,5 L40,0")],
        ),
        cut(
            "a line along a shared side",
            non_zero(vec![
                rect(0.0, 0.0, 60.0, 60.0),
                rect(60.0, 0.0, 120.0, 60.0),
            ]),
            vec![path("M60,-20 L60,80")],
        ),
        cut(
            "a line missing",
            non_zero(vec![circle((0.0, 0.0), 40.0), circle((50.0, 0.0), 40.0)]),
            vec![path("M-60,-80 L120,-70")],
        ),
    ];
    let mut rng = Rng(0x5B5B);
    for k in 0..8 {
        let n = 2 + (rng.next() * 3.0) as usize;
        let sources = (0..n)
            .map(|_| {
                let (x, y) = (150.0 * rng.next(), 150.0 * rng.next());
                let s = 25.0 + 60.0 * rng.next();
                match rng.next() < 0.5 {
                    true => circle((x, y), s),
                    false => {
                        Affine::rotate_about(rng.next(), (x, y)) * rect(x - s, y - s, x + s, y)
                    }
                }
            })
            .collect();
        let cutters = match k % 2 {
            0 => Vec::new(),
            _ => vec![BezPath::from_vec(vec![
                kurbo::PathEl::MoveTo(Point::new(-100.0, 250.0 * rng.next() - 50.0)),
                kurbo::PathEl::LineTo(Point::new(80.0, 250.0 * rng.next() - 50.0)),
                kurbo::PathEl::LineTo(Point::new(260.0, 250.0 * rng.next() - 50.0)),
            ])],
        };
        out.push(cut(&format!("random {k}"), non_zero(sources), cutters));
    }
    out
}

/// The paint source `k` of a set wears.
fn paint(k: usize) -> Color {
    let v = (37 * k % 256) as u8;
    Color::from_rgb8(v, 255 - v, (101 * k % 256) as u8)
}

/// `id`'s first fill, as a literal brush.
fn fill(scene: &Scene, id: NodeId) -> Option<Brush> {
    let f = scene.doc.get(id)?.paint().fills.first()?.clone();
    f.brush.literal().cloned()
}

/// `outline`'s world outline, flattened finely as a cutter is followed.
fn polylines(outline: &BezPath) -> Vec<Vec<Point>> {
    let mut out: Vec<Vec<Point>> = Vec::new();
    kurbo::flatten(outline, 0.01, |el| match el {
        kurbo::PathEl::MoveTo(p) => out.push(vec![p]),
        kurbo::PathEl::LineTo(p) => out.last_mut().unwrap().push(p),
        _ => {}
    });
    out
}

/// Everything wrong with arranging and dividing `set`.
fn builder_case(set: &Set) -> Vec<String> {
    let mut scene = Scene::new();
    let mut sources = Vec::new();
    for (k, (shape, rule)) in set.sources.iter().enumerate() {
        let id = scene.path(shape, *rule);
        scene
            .doc
            .apply(&Transaction(vec![Operation::SetFills {
                id,
                fills: keyed_by_position([mastik_core::Fill {
                    brush: Brush::Solid(paint(k)).into(),
                    visible: true,
                }]),
            }]))
            .unwrap();
        sources.push(id);
    }
    let cutters: Vec<NodeId> = set
        .cutters
        .iter()
        .map(|c| scene.path(c, FillRule::NonZero))
        .collect();
    let selection: Vec<NodeId> = sources.iter().chain(&cutters).copied().collect();
    let layers = scene.layers();
    let world = |id: NodeId| layers.iter().find(|l| l.0 == id).unwrap().1.clone();
    let fills: Vec<Fill> = sources
        .iter()
        .zip(&set.sources)
        .map(|(id, (_, rule))| fill_of(&world(*id), *rule))
        .collect();
    let area = sources
        .iter()
        .map(|id| world(*id).bounding_box())
        .reduce(|a, b| a.union(b))
        .unwrap()
        .inflate(10.0, 10.0);
    let grid = || {
        (0..=common::GRID).flat_map(move |i| {
            (0..=common::GRID).map(move |j| {
                Point::new(
                    area.x0 + area.width() * i as f64 / common::GRID as f64,
                    area.y0 + area.height() * j as f64 / common::GRID as f64,
                )
            })
        })
    };
    let mut out = Vec::new();
    let res = Resolved::rebuild(&scene.doc);
    let arr = match shape_builder::arrange(&scene.doc, &res, &selection) {
        Ok(arr) => arr,
        Err(Refusal::NoOverlap) => {
            let twice = grid().find(|p| {
                fills
                    .iter()
                    .filter(|f| f.contains(*p) == Some(true))
                    .count()
                    > 1
            });
            if let Some(p) = twice {
                out.push(format!(
                    "refused for no overlap, yet ({:.1}, {:.1}) is filled twice",
                    p.x, p.y
                ));
            }
            if !cutters.is_empty() {
                let crossing = cutters.iter().any(|c| {
                    polylines(&world(*c)).iter().any(|line| {
                        !chords(line, |p| {
                            fills
                                .iter()
                                .map(|f| f.contains(p))
                                .fold(Some(false), common::or)
                        })
                        .is_empty()
                    })
                });
                if crossing {
                    out.push("refused for no overlap, yet a cutter crosses a source".into());
                }
            }
            return out;
        }
        Err(e) => return vec![format!("refused: {e:?}")],
    };
    if arr.sources != sources {
        out.push(format!("sources {:?}, not {sources:?}", arr.sources));
    }
    if arr.cutters != cutters {
        out.push(format!("cutters {:?}, not {cutters:?}", arr.cutters));
    }
    let faces: Vec<Fill> = arr.regions.iter().map(|r| Fill::new(&r.path)).collect();
    let (mut gap, mut spill, mut overlap, mut mixed) = (None, None, None, None);
    let mut counts = [0usize; 4];
    for p in grid() {
        let inside: Vec<Option<bool>> = fills.iter().map(|f| f.contains(p)).collect();
        let union = inside.iter().copied().fold(Some(false), common::or);
        let reads: Vec<Option<bool>> = faces.iter().map(|f| f.contains(p)).collect();
        let in_faces: Vec<usize> = (0..reads.len())
            .filter(|k| reads[*k] == Some(true))
            .collect();
        let none = reads.iter().all(|r| *r == Some(false));
        if union == Some(true) && none {
            counts[0] += 1;
            gap.get_or_insert(p);
        }
        if union == Some(false) && !in_faces.is_empty() {
            counts[1] += 1;
            spill.get_or_insert(p);
        }
        if in_faces.len() > 1 {
            counts[2] += 1;
            overlap.get_or_insert(p);
        }
        if let [k] = in_faces[..]
            && inside.iter().all(Option::is_some)
        {
            let set: Vec<usize> = (0..inside.len())
                .filter(|j| inside[*j] == Some(true))
                .collect();
            if set != arr.regions[k].covers {
                counts[3] += 1;
                mixed.get_or_insert((p, set, arr.regions[k].covers.clone()));
            }
        }
    }
    for (what, at, n) in [
        ("filled by a source and by no face", gap, counts[0]),
        ("in a face and filled by no source", spill, counts[1]),
        ("in two faces", overlap, counts[2]),
    ] {
        if let Some(p) = at {
            out.push(format!("{n} points {what}, first ({:.1}, {:.1})", p.x, p.y));
        }
    }
    if let Some((p, set, covers)) = mixed {
        out.push(format!(
            "{} points in a face covering {covers:?} but filled by {set:?}, first ({:.1}, {:.1})",
            counts[3], p.x, p.y
        ));
    }
    for c in &cutters {
        for line in polylines(&world(*c)) {
            let union = |p| {
                fills
                    .iter()
                    .map(|f| f.contains(p))
                    .fold(Some(false), common::or)
            };
            let spans: Vec<Point> = chords(&line, union)
                .into_iter()
                .flatten()
                .filter(|p| faces.iter().any(|f| f.contains(*p) == Some(true)))
                .collect();
            if let Some(p) = spans.first() {
                out.push(format!(
                    "{} points of a cutter inside a face, first ({:.1}, {:.1})",
                    spans.len(),
                    p.x,
                    p.y
                ));
            }
        }
    }
    // Divide: one path per face, and every point shows what it showed.
    let before: Vec<(Fill, Option<Brush>)> = sources
        .iter()
        .zip(fills)
        .map(|(id, f)| (f, fill(&scene, *id)))
        .collect();
    let (tx, group) =
        match shape_builder::divide(&scene.doc, &res, &mut scene.ids, &selection, &arr) {
            Ok(done) => done,
            Err(e) => {
                out.push(format!("divide failed: {e:?}"));
                return out;
            }
        };
    if let Err(e) = scene.doc.apply(&tx) {
        out.push(format!("divide did not apply: {e:?}"));
        return out;
    }
    let res = Resolved::rebuild(&scene.doc);
    let made: Vec<(Fill, Option<Brush>)> = scene
        .doc
        .get(group)
        .unwrap()
        .children()
        .iter()
        .map(|&id| {
            let outline =
                res.world_transform(id).unwrap() * res.local_path(&scene.doc, id).unwrap();
            (
                fill_of(&outline, scene.doc.get(id).unwrap().fill_rule()),
                fill(&scene, id),
            )
        })
        .collect();
    if made.len() != arr.regions.len() {
        out.push(format!(
            "divide made {} paths for {} faces",
            made.len(),
            arr.regions.len()
        ));
    }
    for c in &cutters {
        if scene.doc.get(*c).is_none() {
            out.push("divide took a cutter".into());
        }
    }
    let top = |layers: &[(Fill, Option<Brush>)], p: Point| -> Option<Option<Brush>> {
        let reads: Vec<Option<bool>> = layers.iter().map(|l| l.0.contains(p)).collect();
        if reads.iter().any(Option::is_none) {
            return None;
        }
        Some(
            reads
                .iter()
                .rposition(|r| *r == Some(true))
                .and_then(|k| layers[k].1.clone()),
        )
    };
    let (mut moved, mut first) = (0, None);
    for p in grid() {
        if let (Some(was), Some(now)) = (top(&before, p), top(&made, p))
            && was != now
        {
            moved += 1;
            first.get_or_insert(p);
        }
    }
    if let Some(p) = first {
        out.push(format!(
            "{moved} points show other paint after divide, first ({:.1}, {:.1})",
            p.x, p.y
        ));
    }
    out
}

/// Every set arranged and divided matches the oracle.
///
/// flip: `cut_regions` keeping every face whole → fails at the cutter sets;
/// `filled_regions` keeping every cover of an expanded source → "even-odd squares
/// and a circle"; `Arrangement::top_source` taking the bottom cover → divide's paint;
/// `uncrossed` answering the outline as it came → the even-odd pentagram, the bowtie
/// and the curved eights.
#[test]
fn arrangements_match_the_oracle() {
    let cases = sets();
    common::run_all(&cases, builder_case);
}
