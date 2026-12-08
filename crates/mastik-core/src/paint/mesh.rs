//! Mesh gradients: colours at the crossings of curved row and column lines,
//! blended across each patch between them (Coons patches).
//!
//! The mesh lives in the unit box of the layer's paint box, as a picture's crop
//! does, so it follows the box as the layer is resized and needs no carrying.

use kurbo::{CubicBez, ParamCurve, Point, Vec2};
use peniko::Color;
use peniko::color::{Oklab, PremulColor, Srgb};
use serde::{Deserialize, Serialize};

/// The fewest and most lines a mesh has each way.
pub const LINES: std::ops::RangeInclusive<usize> = 2..=12;

/// One crossing of a row line and a column line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshPoint {
    /// Where it sits, in the unit box.
    pub at: Point,
    pub colour: Color,
    /// The handles toward the point above, right, below and left, as offsets
    /// from `at` in the unit box. A zero handle draws a straight edge.
    #[serde(default)]
    pub handles: [Vec2; 4],
}

/// A grid of [`MeshPoint`]s, row by row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshGradient {
    /// How many row lines run across, top to bottom.
    pub rows: usize,
    /// How many column lines run down, left to right.
    pub cols: usize,
    /// `rows * cols` points, row by row.
    pub points: Vec<MeshPoint>,
    /// Whether colours mix in Oklab (smooth) rather than sRGB.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub smooth: bool,
    /// The whole mesh's opacity, `0.0..=1.0`, as a gradient's is.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
}

fn yes() -> bool {
    true
}
fn is_yes(b: &bool) -> bool {
    *b
}
fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}

impl MeshGradient {
    /// An even `rows` × `cols` grid, each point coloured by `colour(u, v)`, its
    /// handles a third of the way to its neighbours so every edge is straight.
    pub fn grid(rows: usize, cols: usize, colour: impl Fn(f64, f64) -> Color) -> Self {
        let rows = rows.clamp(*LINES.start(), *LINES.end());
        let cols = cols.clamp(*LINES.start(), *LINES.end());
        let (du, dv) = (1.0 / (cols - 1) as f64, 1.0 / (rows - 1) as f64);
        let mut points = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                let (u, v) = (c as f64 * du, r as f64 * dv);
                let h = |on: bool, d: Vec2| if on { d / 3.0 } else { Vec2::ZERO };
                points.push(MeshPoint {
                    at: Point::new(u, v),
                    colour: colour(u, v),
                    handles: [
                        h(r > 0, Vec2::new(0.0, -dv)),
                        h(c + 1 < cols, Vec2::new(du, 0.0)),
                        h(r + 1 < rows, Vec2::new(0.0, dv)),
                        h(c > 0, Vec2::new(-du, 0.0)),
                    ],
                });
            }
        }
        Self {
            rows,
            cols,
            points,
            smooth: true,
            opacity: 1.0,
        }
    }

    /// The point at row `r`, column `c`.
    pub fn point(&self, r: usize, c: usize) -> Option<&MeshPoint> {
        (r < self.rows && c < self.cols)
            .then(|| self.points.get(r * self.cols + c))
            .flatten()
    }

    /// Whether the counts agree and every number is finite and in range
    /// (invariant 8).
    pub fn is_valid(&self) -> bool {
        LINES.contains(&self.rows)
            && LINES.contains(&self.cols)
            && self.points.len() == self.rows * self.cols
            && crate::limits::valid_opacity(self.opacity)
            && self.points.iter().all(|p| {
                p.at.x.is_finite()
                    && p.at.y.is_finite()
                    && p.colour.components.iter().all(|c| c.is_finite())
                    && p.handles.iter().all(|h| h.x.is_finite() && h.y.is_finite())
            })
    }

    /// The mesh made drawable, for the loader: an opacity out of range is held
    /// to it, and counts that disagree with the points lay an even grid at the
    /// counts held to [`LINES`], each point keeping the colour of the point at
    /// its place in the list. Repaired rather than refused, as a texture is
    /// clamped, because the pictures index the points by the counts.
    pub fn repaired(&self) -> Self {
        let opacity = if self.opacity.is_finite() {
            self.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let held = Self {
            opacity,
            ..self.clone()
        };
        if held.is_valid() {
            return held;
        }
        let mut even = Self::grid(self.rows, self.cols, |_, _| Color::TRANSPARENT);
        for (p, was) in even.points.iter_mut().zip(&self.points) {
            if was.colour.components.iter().all(|c| c.is_finite()) {
                p.colour = was.colour;
            }
        }
        Self {
            smooth: self.smooth,
            opacity,
            ..even
        }
    }

    /// Every point's colour, row by row: what a swatch shows of the mesh.
    pub fn colours(&self) -> impl Iterator<Item = Color> + '_ {
        self.points.iter().map(|p| p.colour)
    }

    /// The edge along row line `r` from column `c` to `c + 1`. A zero handle
    /// stands for a third of the way along the chord, so a straight edge is
    /// evenly parameterised.
    pub fn row_edge(&self, r: usize, c: usize) -> CubicBez {
        let (a, b) = (
            &self.points[r * self.cols + c],
            &self.points[r * self.cols + c + 1],
        );
        edge(a, a.handles[RIGHT], b, b.handles[LEFT])
    }

    /// The edge along column line `c` from row `r` to `r + 1`, as [`Self::row_edge`].
    pub fn col_edge(&self, r: usize, c: usize) -> CubicBez {
        let (a, b) = (
            &self.points[r * self.cols + c],
            &self.points[(r + 1) * self.cols + c],
        );
        edge(a, a.handles[DOWN], b, b.handles[UP])
    }

    /// Every edge between neighbouring points, row edges first.
    pub fn edges(&self) -> impl Iterator<Item = (Line, usize, usize, CubicBez)> + '_ {
        let rows =
            (0..self.rows).flat_map(move |r| (0..self.cols - 1).map(move |c| (Line::Row, r, c)));
        let cols =
            (0..self.rows - 1).flat_map(move |r| (0..self.cols).map(move |c| (Line::Column, r, c)));
        rows.chain(cols).map(move |(line, r, c)| {
            let e = match line {
                Line::Row => self.row_edge(r, c),
                Line::Column => self.col_edge(r, c),
            };
            (line, r, c, e)
        })
    }

    /// The point of patch (`r`, `c`) at its parameters (`u` across, `v` down):
    /// the Coons patch bounded by its four edges.
    pub fn patch_point(&self, r: usize, c: usize, u: f64, v: f64) -> Point {
        let (top, bottom) = (self.row_edge(r, c), self.row_edge(r + 1, c));
        let (left, right) = (self.col_edge(r, c), self.col_edge(r, c + 1));
        let lc = top.eval(u).to_vec2().lerp(bottom.eval(u).to_vec2(), v);
        let ld = left.eval(v).to_vec2().lerp(right.eval(v).to_vec2(), u);
        let corners = top
            .p0
            .to_vec2()
            .lerp(top.p3.to_vec2(), u)
            .lerp(bottom.p0.to_vec2().lerp(bottom.p3.to_vec2(), u), v);
        (lc + ld - corners).to_point()
    }

    /// The colour of patch (`r`, `c`) at (`u`, `v`): its corners mixed
    /// bilinearly, premultiplied, in Oklab when smooth and sRGB otherwise.
    pub fn patch_colour(&self, r: usize, c: usize, u: f64, v: f64) -> Color {
        let at = |dr: usize, dc: usize| self.points[(r + dr) * self.cols + c + dc].colour;
        let (u, v) = (u as f32, v as f32);
        let top = mix(at(0, 0), at(0, 1), u, self.smooth);
        let bottom = mix(at(1, 0), at(1, 1), u, self.smooth);
        mix(top, bottom, v, self.smooth)
    }

    /// The patch and its parameters at the mesh's own parameters `s` (across) and
    /// `t` (down), both `0..=1` with each line at an even step.
    fn locate(&self, s: f64, t: f64) -> (usize, usize, f64, f64) {
        let one = |x: f64, lines: usize| {
            let x = x.clamp(0.0, 1.0) * (lines - 1) as f64;
            let i = (x.floor() as usize).min(lines - 2);
            (i, x - i as f64)
        };
        let ((c, u), (r, v)) = (one(s, self.cols), one(t, self.rows));
        (r, c, u, v)
    }

    /// The colour at the mesh's own parameters, as [`Self::locate`] reads them.
    pub fn colour_at(&self, s: f64, t: f64) -> Color {
        let (r, c, u, v) = self.locate(s, t);
        self.patch_colour(r, c, u, v)
    }

    /// Set point `i`'s handle `side` (one of [`UP`], [`RIGHT`], [`DOWN`],
    /// [`LEFT`]) to `to`. With `mirror`, the opposite handle turns to point the
    /// other way, keeping its length, as a smooth path node's do.
    pub fn set_handle(&mut self, i: usize, side: usize, to: Vec2, mirror: bool) {
        let Some(p) = self.points.get_mut(i) else {
            return;
        };
        p.handles[side] = to;
        let opposite = &mut p.handles[(side + 2) % 4];
        let len = opposite.hypot();
        if mirror && len > 0.0 && to.hypot() > 0.0 {
            *opposite = -to.normalize() * len;
        }
    }

    /// The mesh laid out again as an even `rows` × `cols` grid, each new point
    /// taking the colour this mesh has at the same parameters.
    pub fn resized(&self, rows: usize, cols: usize) -> Self {
        Self {
            smooth: self.smooth,
            opacity: self.opacity,
            ..Self::grid(rows, cols, |s, t| self.colour_at(s, t))
        }
    }

    /// The mesh with a new column line through column `c`'s patches at `u`
    /// (`0 < u < 1`). The patches are split where they lie, so the outline and
    /// colours stay put. `None` at the line limit or a parameter at an end.
    pub fn with_column(&self, c: usize, u: f64) -> Option<Self> {
        if self.cols >= *LINES.end() || c + 1 >= self.cols || !(u > 0.0 && u < 1.0) {
            return None;
        }
        let mut points = Vec::with_capacity(self.rows * (self.cols + 1));
        for r in 0..self.rows {
            let e = self.row_edge(r, c);
            let (left, right) = (e.subsegment(0.0..u), e.subsegment(u..1.0));
            let at = left.p3;
            let iso = |pr: usize| self.isocurve(pr, c, u);
            let up = if r > 0 {
                iso(r - 1).p2 - at
            } else {
                Vec2::ZERO
            };
            let down = if r + 1 < self.rows {
                iso(r).p1 - at
            } else {
                Vec2::ZERO
            };
            let row = &self.points[r * self.cols..(r + 1) * self.cols];
            for (i, p) in row.iter().enumerate() {
                let mut p = p.clone();
                if i == c {
                    p.handles[RIGHT] = left.p1 - p.at;
                }
                if i == c + 1 {
                    p.handles[LEFT] = right.p2 - p.at;
                }
                points.push(p);
                if i == c {
                    points.push(MeshPoint {
                        at,
                        colour: mix(row[c].colour, row[c + 1].colour, u as f32, self.smooth),
                        handles: [up, right.p1 - at, down, left.p2 - at],
                    });
                }
            }
        }
        Some(Self {
            cols: self.cols + 1,
            points,
            ..self.clone()
        })
    }

    /// [`Self::with_column`] for a row line through row `r`'s patches at `v`.
    pub fn with_row(&self, r: usize, v: f64) -> Option<Self> {
        self.transposed().with_column(r, v).map(|m| m.transposed())
    }

    /// The mesh without column line `c`, or `None` at two columns. Its
    /// neighbours' handles toward it stretch to the longer edge; a border
    /// line's neighbour moves out to the border, so the mesh still covers what
    /// it did.
    pub fn without_column(&self, c: usize) -> Option<Self> {
        if self.cols <= *LINES.start() || c >= self.cols {
            return None;
        }
        let mut points = Vec::with_capacity(self.rows * (self.cols - 1));
        for r in 0..self.rows {
            let row = &self.points[r * self.cols..(r + 1) * self.cols];
            let mut kept: Vec<MeshPoint> = row
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != c)
                .map(|(_, p)| p.clone())
                .collect();
            // The ratio of the edge's new length to the old, by which the handles
            // along it stretch.
            let stretch = |from: Point, old: Point, new: Point| {
                let was = (old - from).hypot();
                if was > 0.0 {
                    (new - from).hypot() / was
                } else {
                    1.0
                }
            };
            if c == 0 || c + 1 == self.cols {
                // `next` moves out onto the border; `far` is its other neighbour.
                let (next, far, kn, kf, out, inn) = if c == 0 {
                    (1, 2, 0, 1, LEFT, RIGHT)
                } else {
                    (c - 1, c - 2, c - 1, c - 2, RIGHT, LEFT)
                };
                let k = stretch(row[far].at, row[next].at, row[c].at);
                let p = &mut kept[kn];
                p.at = row[c].at;
                p.handles[UP] = row[c].handles[UP];
                p.handles[DOWN] = row[c].handles[DOWN];
                p.handles[out] = Vec2::ZERO;
                p.handles[inn] = row[next].handles[inn] * k;
                kept[kf].handles[out] = row[far].handles[out] * k;
            } else {
                let (a, b) = (row[c - 1].at, row[c + 1].at);
                let (ka, kb) = (stretch(a, row[c].at, b), stretch(b, row[c].at, a));
                kept[c - 1].handles[RIGHT] = row[c - 1].handles[RIGHT] * ka;
                kept[c].handles[LEFT] = row[c + 1].handles[LEFT] * kb;
            }
            points.extend(kept);
        }
        Some(Self {
            cols: self.cols - 1,
            points,
            ..self.clone()
        })
    }

    /// [`Self::without_column`] for row line `r`.
    pub fn without_row(&self, r: usize) -> Option<Self> {
        self.transposed().without_column(r).map(|m| m.transposed())
    }

    /// The column-direction curve of patch (`r`, `c`) at `u`: exactly a cubic,
    /// since a Coons patch is linear in `v` but for its left and right edges.
    fn isocurve(&self, r: usize, c: usize, u: f64) -> CubicBez {
        let (top, bottom) = (self.row_edge(r, c), self.row_edge(r + 1, c));
        let (left, right) = (self.col_edge(r, c), self.col_edge(r, c + 1));
        let c0 = top.p0.to_vec2().lerp(top.p3.to_vec2(), u);
        let c1 = bottom.p0.to_vec2().lerp(bottom.p3.to_vec2(), u);
        let (d0, d1) = (top.eval(u).to_vec2() - c0, bottom.eval(u).to_vec2() - c1);
        let q = |l: Point, rt: Point, k: f64| {
            (l.to_vec2().lerp(rt.to_vec2(), u) + d0.lerp(d1, k)).to_point()
        };
        CubicBez::new(
            q(left.p0, right.p0, 0.0),
            q(left.p1, right.p1, 1.0 / 3.0),
            q(left.p2, right.p2, 2.0 / 3.0),
            q(left.p3, right.p3, 1.0),
        )
    }

    /// The mesh with rows and columns swapped (and x and y), so a row operation
    /// can be written once as a column one.
    fn transposed(&self) -> Self {
        let flip = |v: Vec2| Vec2::new(v.y, v.x);
        let mut points = Vec::with_capacity(self.points.len());
        for c in 0..self.cols {
            for r in 0..self.rows {
                let p = &self.points[r * self.cols + c];
                let h = p.handles;
                points.push(MeshPoint {
                    at: Point::new(p.at.y, p.at.x),
                    colour: p.colour,
                    handles: [flip(h[LEFT]), flip(h[DOWN]), flip(h[RIGHT]), flip(h[UP])],
                });
            }
        }
        Self {
            rows: self.cols,
            cols: self.rows,
            points,
            ..self.clone()
        }
    }

    /// A hash of what the mesh's picture depends on: everything but the opacity,
    /// which the backends apply.
    pub fn picture_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.rows, self.cols, self.smooth).hash(&mut h);
        for p in &self.points {
            for v in [p.at.x, p.at.y]
                .into_iter()
                .chain(p.handles.iter().flat_map(|h| [h.x, h.y]))
            {
                v.to_bits().hash(&mut h);
            }
            for c in p.colour.components {
                c.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }

    /// The mesh drawn into a `width` × `height` picture of its unit box: straight
    /// sRGB RGBA8, row by row, transparent where no patch reaches. The opacity is
    /// left out for the caller to apply.
    ///
    /// Each patch is cut into a grid of small quads, the same count for every
    /// patch so neighbours share their vertices exactly and leave no cracks, and
    /// each triangle's colour is interpolated from its corners'.
    pub fn picture(&self, width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        let mut out = vec![[0.0f32; 4]; w * h];
        let scale = Vec2::new(f64::from(width), f64::from(height));
        let px = |p: Point| Point::new(p.x * scale.x, p.y * scale.y);
        let longest = self
            .edges()
            .map(|(_, _, _, e)| {
                let poly = [e.p0, e.p1, e.p2, e.p3].map(px);
                poly.windows(2).map(|s| s[0].distance(s[1])).sum::<f64>()
            })
            .fold(0.0, f64::max);
        let n = ((longest / PICTURE_QUAD_PX).ceil() as usize).clamp(1, PICTURE_MAX_CUTS);
        let (gw, gh) = ((self.cols - 1) * n + 1, (self.rows - 1) * n + 1);
        let mut verts = Vec::with_capacity(gw * gh);
        for j in 0..gh {
            let r = (j / n).min(self.rows - 2);
            let v = (j - r * n) as f64 / n as f64;
            for i in 0..gw {
                let c = (i / n).min(self.cols - 2);
                let u = (i - c * n) as f64 / n as f64;
                let at = px(self.patch_point(r, c, u, v));
                let colour = self.patch_colour(r, c, u, v).premultiply().components;
                verts.push((at, colour));
            }
        }
        for j in 0..gh - 1 {
            for i in 0..gw - 1 {
                let q = [
                    j * gw + i,
                    j * gw + i + 1,
                    (j + 1) * gw + i + 1,
                    (j + 1) * gw + i,
                ];
                for tri in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    fill_triangle(&mut out, w, h, tri.map(|k| verts[k]));
                }
            }
        }
        let mut bytes = Vec::with_capacity(w * h * 4);
        for p in out {
            let a = p[3].clamp(0.0, 1.0);
            let straight = |c: f32| {
                if a > 0.0 {
                    (c / a).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            };
            for c in [straight(p[0]), straight(p[1]), straight(p[2]), a] {
                bytes.push((c * 255.0 + 0.5) as u8);
            }
        }
        bytes
    }
}

/// How a mesh's picture sits in `frame`: its unit box stretched onto the frame,
/// padded beyond it. A degenerate frame gets the identity.
pub fn framing(frame: kurbo::Rect) -> crate::Framing {
    let (w, h) = (frame.width(), frame.height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return crate::Framing::identity();
    }
    crate::Framing {
        transform: kurbo::Affine::new([w, 0.0, 0.0, h, frame.x0, frame.y0]),
        extend: peniko::Extend::Pad,
        clip: None,
    }
}

/// Which way a line runs: a row line across, a column line down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Row,
    Column,
}

/// Indices into [`MeshPoint::handles`].
pub const UP: usize = 0;
pub const RIGHT: usize = 1;
pub const DOWN: usize = 2;
pub const LEFT: usize = 3;

/// The longest side, in pixels, of the quads [`MeshGradient::picture`] cuts a
/// patch into: small enough that a curved edge and the colour across a quad read
/// as smooth.
const PICTURE_QUAD_PX: f64 = 4.0;
/// The most quads a patch is cut into each way, which bounds the work for a
/// mesh whose few patches cover a large picture.
const PICTURE_MAX_CUTS: usize = 96;

/// The cubic from `a` to `b` leaving along `ha` and arriving along `hb`.
fn edge(a: &MeshPoint, ha: Vec2, b: &MeshPoint, hb: Vec2) -> CubicBez {
    let chord = b.at - a.at;
    let c1 = if ha == Vec2::ZERO {
        a.at + chord / 3.0
    } else {
        a.at + ha
    };
    let c2 = if hb == Vec2::ZERO {
        b.at - chord / 3.0
    } else {
        b.at + hb
    };
    CubicBez::new(a.at, c1, c2, b.at)
}

/// `a` and `b` mixed at `t`, premultiplied, in Oklab when `smooth`. The result
/// is clamped into sRGB, as a mix of two sRGB colours can leave it in Oklab.
pub fn mix(a: Color, b: Color, t: f32, smooth: bool) -> Color {
    let lerp = |p: [f32; 4], q: [f32; 4]| std::array::from_fn(|i| p[i] + (q[i] - p[i]) * t);
    let c = if smooth {
        let (p, q) = (
            a.convert::<Oklab>().premultiply(),
            b.convert::<Oklab>().premultiply(),
        );
        PremulColor::<Oklab>::new(lerp(p.components, q.components))
            .un_premultiply()
            .convert::<Srgb>()
    } else {
        PremulColor::<Srgb>::new(lerp(a.premultiply().components, b.premultiply().components))
            .un_premultiply()
    };
    let mut c = c;
    for v in &mut c.components {
        *v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    c
}

/// Fill the pixels whose centres lie in triangle `t` (inclusive of its edges, so
/// neighbours leave no gap), each taking the premultiplied colour interpolated
/// from the corners. Later triangles overwrite earlier ones.
fn fill_triangle(out: &mut [[f32; 4]], w: usize, h: usize, t: [(Point, [f32; 4]); 3]) {
    let [(a, ca), (b, cb), (c, cc)] = t;
    let area = (b - a).cross(c - a);
    if area.abs() < 1e-12 || !area.is_finite() {
        return;
    }
    let (x0, x1) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
    let (y0, y1) = (a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y));
    let lo = |v: f64| (v - 0.5).ceil().max(0.0) as usize;
    let hi = |v: f64, n: usize| ((v - 0.5).floor() as isize).min(n as isize - 1);
    let (ix1, iy1) = (hi(x1, w), hi(y1, h));
    if ix1 < 0 || iy1 < 0 {
        return;
    }
    const EPS: f64 = 1e-9;
    for y in lo(y0)..=iy1 as usize {
        for x in lo(x0)..=ix1 as usize {
            let p = Point::new(x as f64 + 0.5, y as f64 + 0.5);
            let wa = (c - b).cross(p - b) / area;
            let wb = (a - c).cross(p - c) / area;
            let wc = 1.0 - wa - wb;
            if wa < -EPS || wb < -EPS || wc < -EPS {
                continue;
            }
            let (wa, wb, wc) = (wa as f32, wb as f32, wc as f32);
            out[y * w + x] = std::array::from_fn(|i| ca[i] * wa + cb[i] * wb + cc[i] * wc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An even grid puts its corners on the unit box and its handles inward.
    #[test]
    fn an_even_grid_spans_the_unit_box() {
        let m = MeshGradient::grid(2, 3, |_, _| Color::BLACK);
        assert!(m.is_valid());
        assert_eq!(m.point(1, 2).unwrap().at, Point::new(1.0, 1.0));
        assert_eq!(m.point(0, 0).unwrap().handles[0], Vec2::ZERO);
        assert!((m.point(0, 0).unwrap().handles[1].x - 1.0 / 6.0).abs() < 1e-12);
    }

    const RED: Color = Color::from_rgb8(255, 0, 0);
    const BLUE: Color = Color::from_rgb8(0, 0, 255);
    const LIME: Color = Color::from_rgb8(0, 255, 0);
    const WHITE: Color = Color::WHITE;

    /// A 2 × 2 mesh: red, blue across the top, lime, white across the bottom.
    fn quad(smooth: bool) -> MeshGradient {
        let mut m = MeshGradient::grid(2, 2, |u, v| match (u > 0.5, v > 0.5) {
            (false, false) => RED,
            (true, false) => BLUE,
            (false, true) => LIME,
            (true, true) => WHITE,
        });
        m.smooth = smooth;
        m
    }

    fn pixel(px: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    }

    fn near(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
        a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= tol)
    }

    /// The picture's corners take the corner colours and its middle mixes all four.
    /// flip: `patch_colour` mixing `v` with `u` swapped → fails at the top-right corner.
    #[test]
    fn a_picture_puts_each_corner_colour_in_its_corner() {
        let m = quad(false);
        let px = m.picture(64, 64);
        assert!(near(pixel(&px, 64, 0, 0), [255, 0, 0, 255], 12));
        assert!(near(pixel(&px, 64, 63, 0), [0, 0, 255, 255], 12));
        assert!(near(pixel(&px, 64, 0, 63), [0, 255, 0, 255], 12));
        assert!(near(pixel(&px, 64, 63, 63), [255, 255, 255, 255], 12));
        let mid = pixel(&px, 64, 32, 32);
        assert!(near(mid, [128, 128, 128, 255], 6), "{mid:?}");
    }

    /// A smooth mesh mixes in Oklab: red to blue through a lighter purple than sRGB's.
    /// flip: `mix` ignoring `smooth` → fails at the inequality.
    #[test]
    fn a_smooth_mesh_mixes_in_oklab() {
        let srgb = mix(RED, BLUE, 0.5, false);
        let oklab = mix(RED, BLUE, 0.5, true);
        assert!((srgb.components[0] - 0.5).abs() < 1e-3);
        assert!(oklab.components[0] > srgb.components[0] + 0.05);
    }

    /// A transparent corner fades the mix rather than darkening it: premultiplied.
    #[test]
    fn a_transparent_point_fades_without_darkening() {
        let c = mix(RED, Color::TRANSPARENT, 0.5, false);
        assert!((c.components[3] - 0.5).abs() < 1e-3);
        assert!((c.components[0] - 1.0).abs() < 1e-3, "{c:?}");
    }

    /// Where no patch reaches, the picture is transparent.
    #[test]
    fn the_picture_is_clear_outside_the_mesh() {
        let mut m = quad(false);
        for p in &mut m.points {
            p.at = Point::new(0.25 + p.at.x * 0.5, 0.25 + p.at.y * 0.5);
        }
        let px = m.picture(32, 32);
        assert_eq!(pixel(&px, 32, 1, 1)[3], 0);
        assert_eq!(pixel(&px, 32, 16, 16)[3], 255);
    }

    /// Splitting a column keeps the picture: the new point sits on the old edge with
    /// the colour that was there.
    /// flip: `with_column` taking the new colour from the left point alone → fails at
    /// the colour assertion.
    #[test]
    fn adding_a_column_changes_nothing_visible() {
        let m = quad(false);
        let split = m.with_column(0, 0.25).unwrap();
        assert!(split.is_valid());
        assert_eq!(split.cols, 3);
        let p = split.point(0, 1).unwrap();
        assert!((p.at.x - 0.25).abs() < 1e-9 && p.at.y.abs() < 1e-9);
        let want = mix(RED, BLUE, 0.25, false);
        assert!((p.colour.components[0] - want.components[0]).abs() < 1e-4);
        let (a, b) = (m.picture(48, 48), split.picture(48, 48));
        let worst = a.iter().zip(&b).map(|(p, q)| p.abs_diff(*q)).max().unwrap();
        assert!(worst <= 2, "pictures differ by {worst}");
    }

    /// A curved edge splits on its own curve.
    #[test]
    fn adding_a_column_follows_a_curved_edge() {
        let mut m = quad(false);
        m.points[0].handles[RIGHT] = Vec2::new(0.3, -0.2);
        let split = m.with_column(0, 0.5).unwrap();
        let on = m.row_edge(0, 0).eval(0.5);
        assert!(split.point(0, 1).unwrap().at.distance(on) < 1e-9);
        let (left, right) = (split.row_edge(0, 0), split.row_edge(0, 1));
        assert!(left.eval(0.5).distance(m.row_edge(0, 0).eval(0.25)) < 1e-9);
        assert!(right.eval(0.5).distance(m.row_edge(0, 0).eval(0.75)) < 1e-9);
    }

    /// A row splits as a column does, on the other axis.
    /// flip: `transposed` not swapping the handles → fails at the new point's place.
    #[test]
    fn adding_a_row_splits_the_column_edges() {
        let mut m = quad(false);
        m.points[0].handles[DOWN] = Vec2::new(0.2, 0.3);
        let split = m.with_row(0, 0.5).unwrap();
        assert_eq!((split.rows, split.cols), (3, 2));
        let on = m.col_edge(0, 0).eval(0.5);
        assert!(split.point(1, 0).unwrap().at.distance(on) < 1e-9);
        assert!(split.is_valid());
    }

    /// Removing an inner line stretches its neighbours' handles over the wider edge,
    /// so a straight mesh stays straight and even.
    /// flip: `without_column` not stretching the handles → fails at the handle length.
    #[test]
    fn removing_an_inner_column_keeps_the_edges_straight() {
        let m = MeshGradient::grid(2, 3, |u, _| mix(RED, BLUE, u as f32, false));
        let less = m.without_column(1).unwrap();
        assert_eq!(less.cols, 2);
        let h = less.point(0, 0).unwrap().handles[RIGHT];
        assert!((h.x - 1.0 / 3.0).abs() < 1e-9, "{h:?}");
        assert!(m.without_column(1).unwrap().without_column(0).is_none());
    }

    /// Removing a border line moves its neighbour out to the border, so the mesh
    /// still covers the box.
    /// flip: `without_column` dropping the border line as it is → fails at the corner.
    #[test]
    fn removing_a_border_column_keeps_the_box_covered() {
        let m = MeshGradient::grid(2, 3, |u, _| mix(RED, BLUE, u as f32, false));
        let less = m.without_column(2).unwrap();
        assert_eq!(less.point(0, 1).unwrap().at, Point::new(1.0, 0.0));
        let px = less.picture(16, 16);
        assert_eq!(pixel(&px, 16, 15, 15)[3], 255);
        let tall = MeshGradient::grid(3, 2, |_, v| mix(RED, BLUE, v as f32, false));
        let row = tall.without_row(0).unwrap();
        assert_eq!(row.point(0, 0).unwrap().at, Point::new(0.0, 0.0));
        let h = row.point(0, 0).unwrap().handles[DOWN];
        assert!((h.y - 1.0 / 3.0).abs() < 1e-9, "{h:?}");
    }

    /// Changing the counts lays the lines out evenly and keeps the colours where
    /// they were.
    #[test]
    fn resizing_resamples_the_colours() {
        let m = quad(false);
        let big = m.resized(3, 5);
        assert_eq!((big.rows, big.cols, big.points.len()), (3, 5, 15));
        assert_eq!(big.point(0, 4).unwrap().colour, BLUE);
        assert_eq!(big.point(2, 0).unwrap().colour, LIME);
        let centre = big.point(1, 2).unwrap().colour;
        assert!((centre.components[1] - 0.5).abs() < 1e-3, "{centre:?}");
    }

    /// The picture key ignores opacity and sees a moved point.
    #[test]
    fn the_picture_key_follows_the_picture() {
        let m = quad(true);
        let mut faded = m.clone();
        faded.opacity = 0.5;
        assert_eq!(m.picture_key(), faded.picture_key());
        let mut moved = m.clone();
        moved.points[3].at.x = 0.9;
        assert_ne!(m.picture_key(), moved.picture_key());
    }

    /// A mesh whose points disagree with its counts is refused.
    #[test]
    fn a_mesh_short_of_points_is_invalid() {
        let mut m = MeshGradient::grid(2, 2, |_, _| Color::BLACK);
        m.points.pop();
        assert!(!m.is_valid());
    }

    /// A mesh with no points, zero rows or a stray opacity is repaired into a
    /// valid one; a valid mesh is kept as it is.
    #[test]
    fn a_broken_mesh_is_repaired_into_a_valid_one() {
        let good = MeshGradient::grid(3, 3, |u, _| if u > 0.5 { RED } else { BLUE });
        assert_eq!(good.repaired(), good);
        let mut short = good.clone();
        short.points.truncate(4);
        let fixed = short.repaired();
        assert!(fixed.is_valid());
        assert_eq!((fixed.rows, fixed.cols), (3, 3));
        assert_eq!(fixed.points[0].colour, good.points[0].colour);
        let zero = MeshGradient {
            rows: 0,
            cols: 0,
            points: Vec::new(),
            smooth: false,
            opacity: 7.0,
        };
        let fixed = zero.repaired();
        assert!(fixed.is_valid());
        assert_eq!((fixed.rows, fixed.cols, fixed.opacity), (2, 2, 1.0));
        assert!(!fixed.smooth);
    }
}
