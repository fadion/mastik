//! *Repeat* (`repeat::repeat`) over a catalogue of selections and patterns;
//! every result checked against what the repeat promises rather than a stored
//! answer:
//!
//! - the group holds the originals and `count - 1` blocks of copies, one copy of
//!   each original a block, the originals on top and the copies below them in
//!   order;
//! - the originals stay where they were drawn, every layer under them too;
//! - copy `k` of a layer, and every layer under it, is the original carried by
//!   its step, worked out here: a ring turns `k` steps about its point (or moves
//!   the box's middle there, unturned), and a full ring's next step comes back to
//!   the original; a line or a grid steps by the box's size and the gap.
//!
//! The selections sit on a turned, moved frame, so the world space the steps are
//! taken in is never the parent's.

use crate::common;
use crate::common::scene::Scene;
use mastik_core::kurbo::{Affine, Point, Rect, RoundedRectRadii, Size, Vec2};
use mastik_core::repeat::{self, Grid, Line, Pattern, Place, Ring};
use mastik_core::{NodeId, NodeKind, Operation, Resolved, Transaction};

/// What builds a selection's layers in a scene, answering them.
type Build = fn(&mut Scene) -> Vec<NodeId>;

/// The selections.
fn selections() -> Vec<(&'static str, Build)> {
    fn add(s: &mut Scene, parent: NodeId, kind: NodeKind, at: Affine) -> NodeId {
        let id = s.ids.mint();
        let index = s.doc.get(parent).unwrap().children().len();
        s.doc
            .apply(&Transaction(vec![Operation::CreateNode {
                id,
                parent,
                index,
                kind,
                transform: Some(at),
                name: Some("Tick".into()),
            }]))
            .unwrap();
        id
    }
    fn rect(w: f64, h: f64) -> NodeKind {
        NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        }
    }
    vec![
        ("a rect", |s| {
            vec![add(
                s,
                s.frame,
                rect(30.0, 12.0),
                Affine::translate((200.0, 100.0)),
            )]
        }),
        ("a turned ellipse", |s| {
            let kind = NodeKind::Ellipse {
                size: Size::new(40.0, 16.0),
                arc: Default::default(),
            };
            let at = Affine::translate((150.0, 220.0)) * Affine::rotate(0.7);
            vec![add(s, s.frame, kind, at)]
        }),
        ("a skewed rect", |s| {
            let at = Affine::translate((90.0, 60.0)) * Affine::skew(0.4, 0.0);
            vec![add(s, s.frame, rect(24.0, 24.0), at)]
        }),
        ("two rects", |s| {
            vec![
                add(
                    s,
                    s.frame,
                    rect(20.0, 20.0),
                    Affine::translate((100.0, 100.0)),
                ),
                add(
                    s,
                    s.frame,
                    rect(10.0, 40.0),
                    Affine::translate((135.0, 90.0)),
                ),
            ]
        }),
        ("a group of two", |s| {
            let g = add(
                s,
                s.frame,
                NodeKind::Group,
                Affine::rotate_about(0.5, (60.0, 60.0)),
            );
            add(s, g, rect(20.0, 10.0), Affine::translate((40.0, 40.0)));
            add(
                s,
                g,
                rect(8.0, 30.0),
                Affine::translate((70.0, 50.0)) * Affine::rotate(0.2),
            );
            vec![g]
        }),
    ]
}

/// The patterns, given the selection's world box.
fn patterns(b: Rect) -> Vec<(String, Pattern)> {
    let mut out = Vec::new();
    for (count, turn) in [(2, true), (3, false), (12, true), (12, false), (37, true)] {
        for (pivot, at) in [
            (b.center(), "its middle"),
            (Point::new(b.x0 - 80.0, b.y1 + 30.0), "a point off it"),
        ] {
            out.push((
                format!(
                    "a full ring of {count}{} about {at}",
                    if turn { "" } else { ", unturned" }
                ),
                Pattern::Ring {
                    ring: Ring::full(count, turn),
                    pivot,
                },
            ));
        }
    }
    out.push((
        "a part ring of 5 by 0.3".into(),
        Pattern::Ring {
            ring: Ring {
                count: 5,
                step: 0.3,
                turn: true,
            },
            pivot: Point::new(b.x1 + 40.0, b.y0),
        },
    ));
    for (count, gap, down) in [
        (2, 16.0, false),
        (5, 0.0, true),
        (7, -4.5, false),
        (3, 33.25, true),
    ] {
        out.push((
            format!(
                "a line of {count}, gap {gap}{}",
                if down { ", down" } else { "" }
            ),
            Pattern::Line(Line { count, gap, down }),
        ));
    }
    for (cols, rows, gap) in [
        (3, 2, [16.0, 8.0]),
        (1, 4, [0.0, 5.0]),
        (4, 1, [-2.0, 0.0]),
        (2, 3, [7.5, 7.5]),
    ] {
        out.push((
            format!("a grid of {cols} × {rows}, gap {gap:?}"),
            Pattern::Grid(Grid { cols, rows, gap }),
        ));
    }
    out
}

/// Every layer under `id`, `id` first, in tree order.
fn subtree(s: &Scene, id: NodeId) -> Vec<NodeId> {
    let mut out = vec![id];
    let mut i = 0;
    while i < out.len() {
        out.extend(s.doc.get(out[i]).unwrap().children().iter().copied());
        i += 1;
    }
    out
}

/// How far apart two affines are, coefficient by coefficient.
fn off(a: Affine, b: Affine) -> f64 {
    a.as_coeffs()
        .iter()
        .zip(b.as_coeffs())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

/// The step that carries copy `k` of a selection with world box `b`, worked out
/// from the pattern's own words.
fn expected(pattern: &Pattern, k: usize, b: Rect) -> Affine {
    match *pattern {
        Pattern::Ring { ring, pivot } => {
            let turn = Affine::rotate_about(ring.step * k as f64, pivot);
            match ring.turn {
                true => turn,
                false => Affine::translate(turn * b.center() - b.center()),
            }
        }
        Pattern::Line(l) => {
            let k = k as f64;
            Affine::translate(match l.down {
                false => Vec2::new(k * (b.width() + l.gap), 0.0),
                true => Vec2::new(0.0, k * (b.height() + l.gap)),
            })
        }
        Pattern::Grid(g) => {
            let (col, row) = ((k % g.cols) as f64, (k / g.cols) as f64);
            Affine::translate((col * (b.width() + g.gap[0]), row * (b.height() + g.gap[1])))
        }
    }
}

/// Everything wrong with repeating `build`'s selection as `pattern`.
fn repeat_case(build: Build, pattern: Pattern) -> Vec<String> {
    let mut s = Scene::new();
    let members = build(&mut s);
    let res = Resolved::rebuild(&s.doc);
    let b = members
        .iter()
        .filter_map(|id| res.world_bounds(*id))
        .reduce(|a, c| a.union(c))
        .unwrap();
    let before: Vec<Vec<Affine>> = members
        .iter()
        .map(|m| {
            subtree(&s, *m)
                .iter()
                .map(|id| res.world_transform(*id).unwrap())
                .collect()
        })
        .collect();
    let (tx, made) = match repeat::repeat(&s.doc, &res, &mut s.ids, &members, pattern, Place::Group)
    {
        Ok(done) => done,
        Err(e) => return vec![format!("refused: {e:?}")],
    };
    s.doc.apply(&tx).expect("the repeat applies");
    let res = Resolved::rebuild(&s.doc);
    let mut out = Vec::new();
    let [group] = made[..] else {
        return vec![format!("made {made:?}, not one group")];
    };
    let kids = s.doc.get(group).unwrap().children().to_vec();
    let (n, m) = (pattern.count(), members.len());
    if kids.len() != n * m {
        return vec![format!("the group holds {}, not {n} × {m}", kids.len())];
    }
    if kids[(n - 1) * m..] != members[..] {
        out.push("the originals are not on top of the group".into());
    }
    let tol = 1e-7 * (1.0 + b.width().max(b.height()) + b.x1.abs().max(b.y1.abs()));
    for (i, original) in members.iter().enumerate() {
        let now: Vec<Affine> = subtree(&s, *original)
            .iter()
            .map(|id| res.world_transform(*id).unwrap())
            .collect();
        let moved = now
            .iter()
            .zip(&before[i])
            .map(|(a, c)| off(*a, *c))
            .fold(0.0, f64::max);
        if moved > tol {
            out.push(format!("original {i} moved by {moved:e}"));
        }
        let mut last = None;
        for k in 1..n {
            // Copy `k`'s block is `k` places below the originals.
            let copy = kids[(n - 1 - k) * m + i];
            let layers = subtree(&s, copy);
            if layers.len() != before[i].len() {
                out.push(format!("copy {k} of {i} holds {} layers", layers.len()));
                continue;
            }
            let step = expected(&pattern, k, b);
            let worst = layers
                .iter()
                .zip(&before[i])
                .map(|(id, w)| off(res.world_transform(*id).unwrap(), step * *w))
                .fold(0.0, f64::max);
            if worst > tol {
                out.push(format!("copy {k} of {i} is {worst:e} off its step"));
            }
            last = Some(res.world_transform(copy).unwrap());
        }
        // A full ring's next step comes back round to the original.
        if let (Pattern::Ring { ring, pivot }, Some(w)) = (pattern, last)
            && (ring.step * n as f64 - std::f64::consts::TAU).abs() < 1e-12
        {
            let next = match ring.turn {
                true => Affine::rotate_about(ring.step, pivot) * w,
                false => {
                    let centre = w * (before[i][0].inverse() * b.center());
                    let to = Affine::rotate_about(ring.step, pivot) * centre;
                    Affine::translate(to - centre) * w
                }
            };
            let gap = off(next, before[i][0]);
            if gap > tol {
                out.push(format!("the ring does not close on original {i}: {gap:e}"));
            }
        }
    }
    out
}

/// Every selection repeated every way lands each copy exactly on its step.
///
/// flip: `Ring::carry` turning by `step * (k + 1)` → fails at every ring but an
/// unturned one about its own middle; a line's `carry` stepping across by the
/// width alone → the lines across with a gap.
#[test]
fn repeats_match_the_oracle() {
    let mut cases: Vec<(String, (Build, Pattern))> = Vec::new();
    for (name, build) in selections() {
        let mut s = Scene::new();
        let members = build(&mut s);
        let res = Resolved::rebuild(&s.doc);
        let b = members
            .iter()
            .filter_map(|id| res.world_bounds(*id))
            .reduce(|a, c| a.union(c))
            .unwrap();
        for (p, pattern) in patterns(b) {
            cases.push((format!("{name}, {p}"), (build, pattern)));
        }
    }
    common::run_all(&cases, |(build, pattern)| repeat_case(*build, *pattern));
}
