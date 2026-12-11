//! Drawing a new run with symmetry: the run's images across one axis or two,
//! joined where they meet an axis, or its copies turned about a centre and
//! welded where their ends meet. Pure geometry over [`PenSubpath`]s, in the
//! space whose axes the symmetry is aligned to; the app keeps where the axes
//! are and what draws them.

use super::{PenSubpath, map_subpaths};
use crate::symmetry::{MIN_COPIES, reflect_through, reflection, turn_about};
use kurbo::{Affine, Point, Vec2};

/// `drawn` and its mirror images across the vertical and the horizontal axis
/// crossing at `at`, as asked, joined where an end lies within `tol` of an
/// axis (pulled onto it exactly). *Both axes* is the vertical rule then the
/// horizontal one over what that made, so a quarter drawn from axis to axis
/// closes into a whole.
pub fn mirrored(
    drawn: PenSubpath,
    vertical: bool,
    horizontal: bool,
    at: Point,
    tol: f64,
) -> Vec<PenSubpath> {
    let mut subs = vec![drawn];
    if vertical {
        subs = subs
            .into_iter()
            .flat_map(|s| across(s, true, at.x, tol))
            .collect();
    }
    if horizontal {
        subs = subs
            .into_iter()
            .flat_map(|s| across(s, false, at.y, tol))
            .collect();
    }
    subs
}

/// `s` carried by `map`.
fn carry(s: &PenSubpath, map: Affine) -> PenSubpath {
    let mut one = [s.clone()];
    map_subpaths(&mut one, map);
    let [m] = one;
    m
}

/// One subpath mirrored across one axis, by the joining rule.
fn across(mut s: PenSubpath, vertical: bool, c: f64, tol: f64) -> Vec<PenSubpath> {
    let reflect = reflection(vertical, c);
    let n = s.anchors.len();
    // A reflection turns the winding, so a closed image runs backwards to wind
    // with the run: opposite windings cancel a fill where the two overlap. One
    // already its own image (Both axes after the vertical rule closed it) adds
    // nothing but a coincident twin. Only an exact image counts, one to one with
    // handles: `tol` is the snapping reach, and a run merely within it of its image
    // is not symmetric, so it still takes the image.
    if s.closed {
        let mut m = carry(&s, reflect);
        let size = s
            .anchors
            .iter()
            .map(|a| a.at.x.abs().max(a.at.y.abs()))
            .fold(0.0, f64::max);
        let exact = 1e-6 * (1.0 + size);
        let near = |u: Vec2, v: Vec2| (u - v).hypot() <= exact;
        let mut used = vec![false; n];
        let own = m.anchors.len() == n
            && m.anchors.iter().all(|a| {
                let twin = (0..n).find(|j| {
                    let b = &s.anchors[*j];
                    !used[*j]
                        && (a.at - b.at).hypot() <= exact
                        && ((near(a.out, b.out) && near(a.back, b.back))
                            || (near(a.out, b.back) && near(a.back, b.out)))
                });
                twin.inspect(|j| used[*j] = true).is_some()
            });
        if own {
            return vec![s];
        }
        m.reverse();
        return vec![s, m];
    }
    if n < 2 {
        let m = carry(&s, reflect);
        return vec![s, m];
    }
    let off = |p: Point| match vertical {
        true => (p.x - c).abs(),
        false => (p.y - c).abs(),
    };
    let onto = |p: Point| match vertical {
        true => Point::new(c, p.y),
        false => Point::new(p.x, c),
    };
    let start_on = off(s.anchors[0].at) <= tol;
    let end_on = off(s.anchors[n - 1].at) <= tol;
    if start_on {
        s.anchors[0].at = onto(s.anchors[0].at);
    }
    if end_on {
        s.anchors[n - 1].at = onto(s.anchors[n - 1].at);
    }
    // The image run backwards: from the end's image to the start's.
    let mut back = carry(&s, reflect);
    back.reverse();
    match (start_on, end_on) {
        // Wound with the run as a closed image is, for a fill added later.
        (false, false) => vec![s, back],
        (_, true) => {
            let mut anchors = s.anchors;
            let b = back.anchors;
            if let Some(last) = anchors.last_mut() {
                last.out = b[0].out;
            }
            anchors.extend_from_slice(&b[1..]);
            if start_on {
                // The image of the start comes round onto the start: one anchor.
                if let Some(tail) = anchors.pop() {
                    anchors[0].back = tail.back;
                }
            }
            vec![PenSubpath {
                anchors,
                closed: start_on,
            }]
        }
        (true, false) => {
            let mut anchors = back.anchors;
            if let Some(last) = anchors.last_mut() {
                last.out = s.anchors[0].out;
            }
            anchors.extend_from_slice(&s.anchors[1..]);
            vec![PenSubpath {
                anchors,
                closed: false,
            }]
        }
    }
}

/// Copies turned about a centre, as a new run is drawn with them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radial {
    /// The centre.
    pub at: Point,
    /// How many copies, the drawn one counted; fewer than [`MIN_COPIES`] reads
    /// as that many.
    pub copies: u8,
    /// Each copy mirrored too, across the line halfway through its slice.
    pub reflect: bool,
    /// The angle of the first slice line from the centre.
    pub phase: f64,
}

impl Radial {
    /// The copies, at least [`MIN_COPIES`].
    fn count(&self) -> u8 {
        self.copies.max(MIN_COPIES)
    }

    /// The lines the copies are cut along, as angles from the centre: one slice
    /// line per copy from `phase`, and under `reflect` a mirror line halfway
    /// between each pair, the second of each pair returned.
    pub fn slice_lines(&self) -> Vec<(f64, bool)> {
        let n = self.count();
        let step = std::f64::consts::TAU / f64::from(n);
        let mut out: Vec<(f64, bool)> = (0..n)
            .map(|k| (self.phase + step * f64::from(k), false))
            .collect();
        if self.reflect {
            out.extend((0..n).map(|k| (self.phase + step * (f64::from(k) + 0.5), true)));
        }
        out
    }

    /// `p` pulled onto the centre or one of the lines within `tol`, and what it
    /// landed on: `Some(true)` for the centre, `Some(false)` for a line.
    pub fn snap(&self, p: Point, tol: f64) -> (Point, Option<bool>) {
        let c = self.at;
        if (p - c).hypot() <= tol {
            return (c, Some(true));
        }
        for (angle, _) in self.slice_lines() {
            let d = Vec2::new(angle.cos(), angle.sin());
            let t = (p - c).dot(d);
            if t > 0.0 && d.cross(p - c).abs() <= tol {
                return (c + d * t, Some(false));
            }
        }
        (p, None)
    }

    /// `drawn` and its copies, each mirrored too under `reflect` (across the
    /// line halfway through the first slice, then turned), an open run's ends
    /// within `tol` of the centre or a line pulled onto it. Copies whose ends
    /// meet are welded into one run, and a run whose ends meet closes, so a
    /// petal drawn from line to line closes and a ring drawn from slice to slice
    /// comes round whole.
    pub fn turned(&self, mut drawn: PenSubpath, tol: f64) -> Vec<PenSubpath> {
        let c = self.at;
        let n = self.count();
        let step = std::f64::consts::TAU / f64::from(n);
        let len = drawn.anchors.len();
        if !drawn.closed && len >= 2 {
            for i in [0, len - 1] {
                drawn.anchors[i].at = self.snap(drawn.anchors[i].at, tol).0;
            }
        }
        let size = drawn
            .anchors
            .iter()
            .map(|a| (a.at - c).hypot())
            .fold(0.0, f64::max);
        let exact = 1e-6 * (1.0 + size);
        let mut base = vec![drawn.clone()];
        if self.reflect {
            // A reflection turns the winding, so the image runs backwards to wind
            // with the run, as the mirror's does.
            let mut image = carry(&drawn, reflect_through(c, self.phase + step / 2.0));
            image.reverse();
            base.push(image);
        }
        let mut pieces: Vec<PenSubpath> = Vec::new();
        for k in 0..n {
            let turn = turn_about(c, step * f64::from(k));
            for b in &base {
                let piece = carry(b, turn);
                // A closed run that is already its own copy comes once: an exact
                // copy, one to one with handles, as `across` asks of a mirror's.
                let near = |u: Vec2, v: Vec2| (u - v).hypot() <= exact;
                let twin = |q: &PenSubpath| {
                    let mut used = vec![false; q.anchors.len()];
                    q.closed
                        && q.anchors.len() == piece.anchors.len()
                        && piece.anchors.iter().all(|a| {
                            let j = (0..q.anchors.len()).find(|j| {
                                let b = &q.anchors[*j];
                                !used[*j]
                                    && (a.at - b.at).hypot() <= exact
                                    && ((near(a.out, b.out) && near(a.back, b.back))
                                        || (near(a.out, b.back) && near(a.back, b.out)))
                            });
                            j.inspect(|j| used[*j] = true).is_some()
                        })
                };
                if !(piece.closed && pieces.iter().any(twin)) {
                    pieces.push(piece);
                }
            }
        }
        weld(pieces, exact)
    }
}

/// Open runs whose ends meet within `exact` joined into one, either way round,
/// the join keeping the arriving handle of one and the leaving handle of the
/// other. A run whose two ends meet is closed first, and again after each join,
/// so petals that share the centre close one by one rather than chaining.
fn weld(mut pieces: Vec<PenSubpath>, exact: f64) -> Vec<PenSubpath> {
    let meet = |a: Point, b: Point| (a - b).hypot() <= exact;
    let close = |s: &mut PenSubpath| {
        let n = s.anchors.len();
        if !s.closed && n > 2 && meet(s.anchors[0].at, s.anchors[n - 1].at) {
            let tail = s.anchors.pop().expect("more than two");
            s.anchors[0].back = tail.back;
            s.closed = true;
        }
    };
    pieces.iter_mut().for_each(close);
    let first = |s: &PenSubpath| s.anchors.first().map(|a| a.at);
    let last = |s: &PenSubpath| s.anchors.last().map(|a| a.at);
    let join = |mut a: PenSubpath, b: PenSubpath| {
        if let (Some(end), Some(start)) = (a.anchors.last_mut(), b.anchors.first()) {
            end.out = start.out;
        }
        a.anchors.extend_from_slice(&b.anchors[1..]);
        a
    };
    'again: loop {
        for i in 0..pieces.len() {
            for j in 0..pieces.len() {
                let (a, b) = (&pieces[i], &pieces[j]);
                if i == j || a.closed || b.closed || a.anchors.len() < 2 || b.anchors.len() < 2 {
                    continue;
                }
                let (Some(a0), Some(a1), Some(b0), Some(b1)) =
                    (first(a), last(a), first(b), last(b))
                else {
                    continue;
                };
                // Only where two ends meet: where more do (copies drawn from the
                // centre), any pairing is a guess, and each copy closes on its own.
                let ends_at = |p: Point| {
                    pieces
                        .iter()
                        .filter(|s| !s.closed && s.anchors.len() >= 2)
                        .flat_map(|s| [first(s), last(s)])
                        .flatten()
                        .filter(|q| meet(*q, p))
                        .count()
                };
                let way = if meet(a1, b0) && ends_at(a1) == 2 {
                    0
                } else if meet(a1, b1) && ends_at(a1) == 2 {
                    1
                } else if meet(a0, b0) && ends_at(a0) == 2 {
                    2
                } else {
                    continue;
                };
                let (hi, lo) = (i.max(j), i.min(j));
                let one = pieces.remove(hi);
                let other = pieces.remove(lo);
                let (mut a, mut b) = if i > j { (one, other) } else { (other, one) };
                match way {
                    1 => b.reverse(),
                    2 => a.reverse(),
                    _ => {}
                }
                let mut joined = join(a, b);
                close(&mut joined);
                pieces.push(joined);
                continue 'again;
            }
        }
        break;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::PenAnchor;

    /// A closed run whose anchors land on its turned copies' anchors is its own
    /// copy only if the handles match too: one bulging edge takes every copy,
    /// and a plain square still comes once.
    /// flip: `turned`'s twin test comparing anchors alone → fails at "a bulge".
    #[test]
    fn a_closed_run_is_its_own_copy_only_with_its_handles() {
        let square = |bulge: Vec2| PenSubpath {
            anchors: vec![
                PenAnchor::smooth(Point::new(10.0, 10.0), bulge),
                PenAnchor::corner(Point::new(-10.0, 10.0)),
                PenAnchor::corner(Point::new(-10.0, -10.0)),
                PenAnchor::corner(Point::new(10.0, -10.0)),
            ],
            closed: true,
        };
        let radial = Radial {
            at: Point::ZERO,
            copies: 4,
            reflect: false,
            phase: 0.0,
        };
        assert_eq!(radial.turned(square(Vec2::ZERO), 1.0).len(), 1, "a square");
        assert_eq!(
            radial.turned(square(Vec2::new(0.0, 5.0)), 1.0).len(),
            4,
            "a bulge"
        );
    }
}
