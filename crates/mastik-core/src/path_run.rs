//! A path as runs of cubic segments, and the box map that lays one shape over
//! another's box: what *Apply brush* and *Blend shapes* both run along.

use crate::kurbo::{Affine, BezPath, CubicBez, Line, PathEl, PathSeg, Rect};

/// One subpath as cubic segments, and whether it closes.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub(crate) segs: Vec<CubicBez>,
    pub(crate) closed: bool,
}

/// `seg` raised to a cubic: a line's handles at its thirds.
fn cubic(seg: PathSeg) -> CubicBez {
    match seg {
        PathSeg::Line(Line { p0, p1 }) => {
            CubicBez::new(p0, p0.lerp(p1, 1.0 / 3.0), p0.lerp(p1, 2.0 / 3.0), p1)
        }
        PathSeg::Quad(q) => q.raise(),
        PathSeg::Cubic(c) => c,
    }
}

/// `path`'s subpaths as runs, dropping segments with no length: those whose
/// every point sits on the first. A subpath left with no segment is dropped.
pub(crate) fn runs(path: &BezPath) -> Vec<Run> {
    crate::geometry::subpaths(path)
        .into_iter()
        .filter_map(|sub| {
            let closed = matches!(sub.elements().last(), Some(PathEl::ClosePath));
            let segs: Vec<CubicBez> = sub
                .segments()
                .map(cubic)
                .filter(|c| [c.p1, c.p2, c.p3].iter().any(|p| c.p0.distance(*p) > 1e-9))
                .collect();
            (!segs.is_empty()).then_some(Run { segs, closed })
        })
        .collect()
}

/// The map of world space taking box `from` onto box `to`: centre onto centre,
/// each side scaled to the other's. A side too thin to scale from or to keeps
/// its scale, so a line's box maps without a singular transform.
pub(crate) fn box_onto(from: Rect, to: Rect) -> Affine {
    let ratio = |a: f64, b: f64| match a > 1e-9 && b > 1e-9 {
        true => b / a,
        false => 1.0,
    };
    Affine::translate(to.center().to_vec2())
        * Affine::scale_non_uniform(
            ratio(from.width(), to.width()),
            ratio(from.height(), to.height()),
        )
        * Affine::translate(-from.center().to_vec2())
}
