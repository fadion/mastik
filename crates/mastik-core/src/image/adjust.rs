//! A picture's adjustments: the amounts, the tone curves and their Levels,
//! colour balance and duotone, and the one pipeline they resolve to.

use super::*;

/// How many samples a tone curve is written as.
///
/// **33, and the number is part of the format**: the length of the `tableValues`
/// list an SVG export writes, which the pixel path evaluates identically.
pub const TONE_STEPS: usize = 33;

/// The most inner points a tone curve holds ([`CurvePoints`]).
pub const CURVE_POINTS: usize = 8;

/// The inner points of the Curves tab's one master curve, in order of input.
///
/// **Stored between the curve's ends**, not on the picture's tone axis: `x = 0` is
/// the black point's input and `x = 1` the white point's, `y = 0` is fade's level
/// and `y = 1` white. Moving an end therefore carries the points with it, and no
/// end can pass a point. A fixed array and a count, so [`ImageAdjust`] stays
/// `Copy`; the file writes it as a list of `[x, y]` pairs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<[f32; 2]>", into = "Vec<[f32; 2]>")]
pub struct CurvePoints {
    /// The first `len` are the points; the rest stay zero, so `PartialEq` holds.
    points: [[f32; 2]; CURVE_POINTS],
    len: u8,
}

impl CurvePoints {
    /// No inner points: the curve is the straight line between its ends.
    pub const EMPTY: Self = Self {
        points: [[0.0; 2]; CURVE_POINTS],
        len: 0,
    };

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn as_slice(&self) -> &[[f32; 2]] {
        &self.points[..self.len()]
    }

    /// Put `p` in its place by input, or [`None`] when the curve is full or a
    /// point already sits at that input. Answers the new point's index.
    pub fn insert(&mut self, p: [f32; 2]) -> Option<usize> {
        if self.len() == CURVE_POINTS || self.as_slice().iter().any(|q| q[0] == p[0]) {
            return None;
        }
        let at = self.as_slice().iter().take_while(|q| q[0] < p[0]).count();
        let n = self.len();
        self.points.copy_within(at..n, at + 1);
        self.points[at] = p;
        self.len += 1;
        Some(at)
    }

    /// Move point `i`, which the caller keeps between its neighbours.
    pub fn set(&mut self, i: usize, p: [f32; 2]) {
        if i < self.len() {
            self.points[i] = p;
        }
    }

    pub fn remove(&mut self, i: usize) {
        let n = self.len();
        if i < n {
            self.points.copy_within(i + 1..n, i);
            self.points[n - 1] = [0.0; 2];
            self.len -= 1;
        }
    }

    /// Whether these points describe a curve: every coordinate inside `0..=1`,
    /// and inputs rising strictly inside the ends, each at least `f32::EPSILON`
    /// past the one before (the ends included): a slope over a smaller gap
    /// overflows, and the curve would be `NaN`.
    fn is_usable(&self) -> bool {
        let pts = self.as_slice();
        let inputs = std::iter::once(0.0)
            .chain(pts.iter().map(|p| p[0]))
            .chain(std::iter::once(1.0));
        let rising = inputs
            .clone()
            .zip(inputs.skip(1))
            .all(|(a, b)| b - a >= f32::EPSILON);
        pts.iter()
            .all(|p| p.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
            && rising
    }

    /// The curve through `(0, 0)`, these points and `(1, 1)` at `t`: a monotone
    /// cubic (Fritsch–Carlson), so between two points it never overshoots
    /// either and a rising run of points draws a rising curve.
    pub fn eval(&self, t: f32) -> f32 {
        if self.is_empty() {
            return t;
        }
        let mut xs = [0.0f32; CURVE_POINTS + 2];
        let mut ys = [0.0f32; CURVE_POINTS + 2];
        let n = self.len() + 2;
        for (i, p) in self.as_slice().iter().enumerate() {
            (xs[i + 1], ys[i + 1]) = (p[0], p[1]);
        }
        (xs[n - 1], ys[n - 1]) = (1.0, 1.0);
        let t = t.clamp(0.0, 1.0);
        let k = (1..n - 1).take_while(|&i| xs[i] <= t).count();
        let slope = |i: usize| (ys[i + 1] - ys[i]) / (xs[i + 1] - xs[i]);
        // A knot's tangent: the mean of the slopes either side, flat where they
        // disagree in sign (a peak or a valley), one-sided at the two ends.
        let tangent = |i: usize| {
            if i == 0 {
                slope(0)
            } else if i == n - 1 {
                slope(n - 2)
            } else {
                let (a, b) = (slope(i - 1), slope(i));
                if a * b <= 0.0 { 0.0 } else { (a + b) / 2.0 }
            }
        };
        let d = slope(k);
        let (mut m0, mut m1) = (tangent(k), tangent(k + 1));
        if d == 0.0 {
            (m0, m1) = (0.0, 0.0);
        } else {
            // The bound that keeps the segment monotone: (α, β) inside the
            // circle of radius 3.
            let (a, b) = (m0 / d, m1 / d);
            let r = a * a + b * b;
            // Past `f32` (a segment rising next to nothing between far steeper
            // tangents) the bound's limit is flat.
            if !r.is_finite() {
                (m0, m1) = (0.0, 0.0);
            } else if r > 9.0 {
                let tau = 3.0 / r.sqrt();
                (m0, m1) = (tau * a * d, tau * b * d);
            }
        }
        let h = xs[k + 1] - xs[k];
        let s = (t - xs[k]) / h;
        let (s2, s3) = (s * s, s * s * s);
        let y = (2.0 * s3 - 3.0 * s2 + 1.0) * ys[k]
            + (s3 - 2.0 * s2 + s) * h * m0
            + (-2.0 * s3 + 3.0 * s2) * ys[k + 1]
            + (s3 - s2) * h * m1;
        y.clamp(0.0, 1.0)
    }
}

impl Default for CurvePoints {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl TryFrom<Vec<[f32; 2]>> for CurvePoints {
    type Error = String;

    /// More points than the curve holds is refused, not cut: cutting would
    /// draw a curve the file does not describe.
    fn try_from(v: Vec<[f32; 2]>) -> Result<Self, String> {
        if v.len() > CURVE_POINTS {
            return Err(format!(
                "a tone curve holds at most {CURVE_POINTS} points, not {}",
                v.len()
            ));
        }
        let mut out = Self::EMPTY;
        out.points[..v.len()].copy_from_slice(&v);
        out.len = v.len() as u8;
        Ok(out)
    }
}

impl From<CurvePoints> for Vec<[f32; 2]> {
    fn from(c: CurvePoints) -> Self {
        c.as_slice().to_vec()
    }
}

/// The per-pixel adjustments an image fill carries: the amounts in
/// [`Adjustment::ALL`], each `0.0` at rest and running over [`Adjustment::range`],
/// duotone's two colours, the Curves tab's inner points (the master curve's and
/// each channel's), and colour balance.
///
/// **Per fill, not per image** (on [`ImageRef`], not [`ImageEntry`]). **Every amount
/// is zero at rest**, so the default is the identity (§5.11); the duotone colours
/// draw nothing while [`Self::duotone`] is zero. They are one pipeline
/// ([`ImageAdjust::pipeline`]) shared by the three writers; nothing else should
/// reimplement what a slider does.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageAdjust {
    /// Stops of exposure: the picture is multiplied by `2^exposure`, so `-1` is
    /// half the light and `+1` is twice it.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub exposure: f32,
    /// Tone spread about mid-grey.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub contrast: f32,
    /// Colourfulness. `-1` is greyscale; `+1` is twice as saturated.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub saturation: f32,
    /// Warm (`+`, more red and less blue) to cool (`-`).
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub temperature: f32,
    /// Magenta (`+`) to green (`-`) — the second axis of a white balance.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub tint: f32,
    /// Lifts (`+`) or recovers (`-`) the bright end, leaving the dark end alone.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub highlights: f32,
    /// Lifts (`+`) or deepens (`-`) the dark end, leaving the bright end alone.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub shadows: f32,
    /// Turns the lightest tones white, `0..=1`: input over `1 − white_point` maps
    /// to white. The curve's white end.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub white_point: f32,
    /// Levels' midtone, `-1..=1`: a gamma on the tones between the black and the
    /// white point, `+1` brightening the middle (exponent ⅓) and `-1` darkening
    /// it (exponent 3), the ends held. See [`ImageAdjust::midtone_exponent`].
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub midpoint: f32,
    /// Turns the darkest tones black, `0..=1`: input under `black_point` maps to
    /// black. The input of the curve's black end.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub black_point: f32,
    /// Turns every colour round the wheel: `±1` is half a turn either way.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub hue: f32,
    /// Lifts black towards grey, `0..=1`: black becomes `fade` grey and white
    /// stays. The output of the curve's black end.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub fade: f32,
    /// Pulls white down towards grey, `0..=1`: white becomes `1 − dim` and black
    /// stays. The output of the curve's white end, as [`Self::fade`] is the black
    /// end's.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub dim: f32,
    /// Drains the colour, `0..=1`: `1` is grey.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub greyscale: f32,
    /// Swaps light for dark, `0..=1`: `1` is the negative and `0.5` flat grey.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub invert: f32,
    /// How far the picture is remapped onto [`Self::duotone_dark`] →
    /// [`Self::duotone_light`] by its luminance, `0..=1`.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub duotone: f32,
    /// What black maps to under [`Self::duotone`]. Its alpha is not read.
    #[serde(default = "duotone_dark", skip_serializing_if = "is_duotone_dark")]
    pub duotone_dark: Color,
    /// What white maps to under [`Self::duotone`]. Its alpha is not read.
    #[serde(default = "duotone_light", skip_serializing_if = "is_duotone_light")]
    pub duotone_light: Color,
    /// The Curves tab's inner points, between the ends that [`Self::black_point`],
    /// [`Self::white_point`] and [`Self::fade`] place.
    #[serde(default, skip_serializing_if = "CurvePoints::is_empty")]
    pub curve: CurvePoints,
    /// Red's, green's and blue's own curves, run after the master one on their
    /// channel alone. Inner points only, on the channel's own axes: each curve's
    /// ends are fixed at black-to-black and white-to-white.
    #[serde(default, skip_serializing_if = "curves_straight")]
    pub curves: [CurvePoints; 3],
    /// Red's, green's and blue's own Levels ends and midtone, which place each
    /// channel's curve on its graph as the master's five amounts place the master
    /// curve. Run after the master curve, on the channel alone.
    #[serde(default, skip_serializing_if = "levels_neutral")]
    pub levels: [Levels; 3],
    /// Colour balance, `[tone][axis]` in [`BalanceTone::ALL`] × [`BalanceAxis::ALL`]
    /// order, each `-1..=1`. Axis `c` shifts channel `c` alone, weighted by that
    /// channel's own value ([`balance_shift`]), so it folds into the channel's
    /// tone table and never mixes one channel into another.
    #[serde(default, skip_serializing_if = "balance_neutral")]
    pub balance: [[f32; 3]; 3],
}

fn is_neutral(v: &f32) -> bool {
    *v == 0.0
}

fn curves_straight(c: &[CurvePoints; 3]) -> bool {
    c.iter().all(CurvePoints::is_empty)
}

fn balance_neutral(b: &[[f32; 3]; 3]) -> bool {
    b.iter().flatten().all(|v| *v == 0.0)
}

fn levels_neutral(l: &[Levels; 3]) -> bool {
    l.iter().all(Levels::is_neutral)
}

/// One curve's Levels: where its black and white ends sit, and the midtone's
/// gamma between them. The master curve's are [`ImageAdjust`]'s own five
/// amounts ([`ImageAdjust::master_levels`]); each channel's are
/// [`ImageAdjust::levels`]. Every amount is zero at rest, over the range
/// [`Adjustment::range`] gives its master namesake.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Levels {
    /// Input under this maps to black (or to [`Self::fade`]).
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub black_point: f32,
    /// Input over `1 − white_point` maps to white (or to `1 − dim`).
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub white_point: f32,
    /// The midtone's gamma, `-1..=1`; see [`Self::midtone_exponent`].
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub midpoint: f32,
    /// What black comes out as, `0..=1`.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub fade: f32,
    /// How far white comes out below white, `0..=1`.
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub dim: f32,
}

impl Levels {
    pub const NEUTRAL: Levels = Levels {
        black_point: 0.0,
        white_point: 0.0,
        midpoint: 0.0,
        fade: 0.0,
        dim: 0.0,
    };

    /// Compared exactly, as [`ImageAdjust::is_default`] is.
    pub fn is_neutral(&self) -> bool {
        *self == Self::NEUTRAL
    }

    /// The five amounts, in black point, white point, midpoint, fade, dim order.
    pub fn amounts(&self) -> [f32; 5] {
        [
            self.black_point,
            self.white_point,
            self.midpoint,
            self.fade,
            self.dim,
        ]
    }

    /// Every amount finite and inside its master namesake's range.
    pub fn is_usable(&self) -> bool {
        let unit = [self.black_point, self.white_point, self.fade, self.dim];
        unit.iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
            && self.midpoint.is_finite()
            && (-1.0..=1.0).contains(&self.midpoint)
    }

    /// Where the curve's black end and white end sit on its graph, as
    /// `[input, output]`: the black end at (black point, fade) and the white end
    /// at (1 − white point, 1 − dim).
    pub fn ends(&self) -> ([f32; 2], [f32; 2]) {
        (
            [self.black_point, self.fade],
            [1.0 - self.white_point, 1.0 - self.dim],
        )
    }

    /// The gamma [`Self::midpoint`] puts on the tones between the ends: `3^−m`,
    /// so `+1` is ⅓ (brighter) and `-1` is 3.
    pub fn midtone_exponent(&self) -> f32 {
        3f32.powf(-self.midpoint)
    }

    /// The input the midtone triangle marks: where the tones between the ends
    /// come out half way, the middle of the ends at rest.
    pub fn midpoint_input(&self) -> f32 {
        let (lo, hi) = (self.black_point, 1.0 - self.white_point);
        lo + 0.5f32.powf(1.0 / self.midtone_exponent()) * (hi - lo)
    }

    /// The [`Self::midpoint`] that puts the midtone triangle at input `x`, held
    /// inside its range; `0` when the ends meet.
    pub fn midpoint_at(&self, x: f32) -> f32 {
        let (lo, hi) = (self.black_point, 1.0 - self.white_point);
        if hi - lo <= f32::EPSILON {
            return 0.0;
        }
        // 3^−m = ln ½ / ln t, so m = −log₃(ln ½ / ln t).
        let t = ((x - lo) / (hi - lo)).clamp(0.01, 0.99);
        let exponent = 0.5f32.ln() / t.ln();
        (-exponent.ln() / 3f32.ln()).clamp(-1.0, 1.0)
    }

    /// A stored inner point ([`CurvePoints`]) as the graph shows it, on the
    /// curve's tone axes: carried by the ends and by the midtone's gamma, which
    /// runs before the points, so each point stays on the drawn curve.
    pub fn shown(&self, p: [f32; 2]) -> [f32; 2] {
        let ([x0, y0], [x1, y1]) = self.ends();
        let t = p[0].powf(1.0 / self.midtone_exponent());
        [x0 + t * (x1 - x0), y0 + p[1] * (y1 - y0)]
    }

    /// A point on the graph as an inner point stores it; [`Self::shown`]
    /// undone. Ends that meet store `0`.
    pub fn stored(&self, p: [f32; 2]) -> [f32; 2] {
        let ([x0, y0], [x1, y1]) = self.ends();
        let along = |v: f32, a: f32, b: f32| {
            if (b - a).abs() > f32::EPSILON {
                ((v - a) / (b - a)).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let t = along(p[0], x0, x1);
        [t.powf(self.midtone_exponent()), along(p[1], y0, y1)]
    }

    /// `curve` placed by these Levels, at input `x`: flat at fade under the
    /// black point, `1 − dim` over the white point, and between them the
    /// midtone's gamma, then the inner points' monotone cubic.
    ///
    /// Ends that cross (black point past the white point's input) make a step
    /// half way between them, so every in-range pair still draws.
    pub fn at(&self, curve: &CurvePoints, x: f32) -> f32 {
        let (lo, hi) = (self.black_point, 1.0 - self.white_point);
        let y = if hi <= lo {
            if x < (lo + hi) / 2.0 { 0.0 } else { 1.0 }
        } else if x <= lo {
            0.0
        } else if x >= hi {
            1.0
        } else {
            let t = (x - lo) / (hi - lo);
            let t = if self.midpoint == 0.0 {
                t
            } else {
                t.powf(self.midtone_exponent())
            };
            curve.eval(t)
        };
        self.fade + (1.0 - self.dim - self.fade) * y
    }
}

/// Colour balance's tonal ranges, which the Light rows' *Shadows* and
/// *Highlights* name too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BalanceTone {
    Shadows,
    Midtones,
    Highlights,
}

impl BalanceTone {
    pub const ALL: [BalanceTone; 3] = [Self::Shadows, Self::Midtones, Self::Highlights];

    pub fn label(self) -> &'static str {
        match self {
            Self::Shadows => "Shadows",
            Self::Midtones => "Midtones",
            Self::Highlights => "Highlights",
        }
    }

    /// The tone's name in the snapshot's `balance` map.
    pub fn key(self) -> &'static str {
        match self {
            Self::Shadows => "shadows",
            Self::Midtones => "midtones",
            Self::Highlights => "highlights",
        }
    }

    /// The row in [`ImageAdjust::balance`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// How much of a full shift this tone gives a channel at value `v`: the
    /// shadows' `(1−v)²` and the highlights' `v²` leave the other end alone, as
    /// the Light rows do, and the midtones' bump is zero at both ends.
    ///
    /// The strengths keep a channel's curve rising at every value with all three
    /// tones at full either way: the slope at either end is at least
    /// `1 − 2·0.25 − 0.48`.
    fn weight(self, v: f32) -> f32 {
        match self {
            Self::Shadows => 0.25 * (1.0 - v) * (1.0 - v),
            Self::Midtones => 0.48 * v * (1.0 - v),
            Self::Highlights => 0.25 * v * v,
        }
    }
}

/// Colour balance's three axes; axis `i` moves channel `i` (red, green, blue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BalanceAxis {
    CyanRed,
    MagentaGreen,
    YellowBlue,
}

impl BalanceAxis {
    pub const ALL: [BalanceAxis; 3] = [Self::CyanRed, Self::MagentaGreen, Self::YellowBlue];

    /// The row's word: the colour at `-100`, then the one at `+100`.
    pub fn label(self) -> &'static str {
        match self {
            Self::CyanRed => "Cyan · Red",
            Self::MagentaGreen => "Magenta · Green",
            Self::YellowBlue => "Yellow · Blue",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::CyanRed => "More red to the right, more cyan to the left",
            Self::MagentaGreen => "More green to the right, more magenta to the left",
            Self::YellowBlue => "More blue to the right, more yellow to the left",
        }
    }

    /// The axis's name in the snapshot's `balance` map.
    pub fn key(self) -> &'static str {
        match self {
            Self::CyanRed => "cyan_red",
            Self::MagentaGreen => "magenta_green",
            Self::YellowBlue => "yellow_blue",
        }
    }

    /// The column in [`ImageAdjust::balance`], which is also the channel it moves.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Channel value `v` after colour balance's `shifts` for that channel, one per
/// [`BalanceTone::ALL`], clamped to `0..=1`.
fn balance_shift(shifts: [f32; 3], v: f32) -> f32 {
    let moved: f32 = BalanceTone::ALL
        .iter()
        .zip(shifts)
        .map(|(t, s)| s * t.weight(v))
        .sum();
    (v + moved).clamp(0.0, 1.0)
}

/// Duotone's dark end before anyone picks one: a deep indigo.
pub const DUOTONE_DARK: Color = Color::from_rgba8(0x23, 0x21, 0x5c, 0xff);
/// Duotone's light end before anyone picks one: a warm apricot.
pub const DUOTONE_LIGHT: Color = Color::from_rgba8(0xf7, 0xb2, 0x67, 0xff);

fn duotone_dark() -> Color {
    DUOTONE_DARK
}

fn duotone_light() -> Color {
    DUOTONE_LIGHT
}

fn is_duotone_dark(c: &Color) -> bool {
    *c == DUOTONE_DARK
}

fn is_duotone_light(c: &Color) -> bool {
    *c == DUOTONE_LIGHT
}

impl Default for ImageAdjust {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

impl ImageAdjust {
    /// Nothing adjusted; what *reset* puts back.
    pub const NEUTRAL: Self = Self {
        exposure: 0.0,
        contrast: 0.0,
        saturation: 0.0,
        temperature: 0.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
        white_point: 0.0,
        midpoint: 0.0,
        black_point: 0.0,
        hue: 0.0,
        fade: 0.0,
        dim: 0.0,
        greyscale: 0.0,
        invert: 0.0,
        duotone: 0.0,
        duotone_dark: DUOTONE_DARK,
        duotone_light: DUOTONE_LIGHT,
        curve: CurvePoints::EMPTY,
        curves: [CurvePoints::EMPTY; 3],
        levels: [Levels::NEUTRAL; 3],
        balance: [[0.0; 3]; 3],
    };

    /// How many numbers [`Self::key_bits`] answers.
    pub const KEY_LEN: usize = Adjustment::ALL.len() + 8 + 4 * (1 + 2 * CURVE_POINTS) + 15 + 9;

    /// Whether this is the value a missing key means (§5.11). **Compared exactly,
    /// and a non-finite value is not neutral**: a `NaN` must reach
    /// [`Self::pipeline`], which refuses it. Picked duotone colours are kept in the
    /// file while the amount is zero, as a crop is while the mode is not Crop.
    pub fn is_default(&self) -> bool {
        Adjustment::ALL.iter().all(|k| k.of(self) == 0.0)
            && self.duotone_dark == DUOTONE_DARK
            && self.duotone_light == DUOTONE_LIGHT
            && self.curve.is_empty()
            && curves_straight(&self.curves)
            && levels_neutral(&self.levels)
            && balance_neutral(&self.balance)
    }

    /// How many of colour balance's nine amounts are off zero.
    pub fn balance_moved(&self) -> usize {
        self.balance.iter().flatten().filter(|v| **v != 0.0).count()
    }

    /// Write one colour-balance amount, held inside `-1..=1` as
    /// [`Adjustment::set`] holds the others.
    pub fn set_balance(&mut self, tone: BalanceTone, axis: BalanceAxis, v: f32) {
        let v = if v.is_finite() {
            v.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.balance[tone.index()][axis.index()] = v;
    }

    /// Every slider back to zero, duotone back to its own colours and the curves
    /// back to straight lines.
    pub fn reset(&mut self) {
        *self = Self::NEUTRAL;
    }

    /// Every number this draws with, as bits, for a cache key: the amounts in
    /// [`Adjustment::ALL`]'s order, the two duotone colours, then each curve's
    /// point count and its points (master, red, green, blue; unused slots are
    /// zero), then each channel's Levels, then colour balance.
    pub fn key_bits(&self) -> [u32; Self::KEY_LEN] {
        let mut out = [0u32; Self::KEY_LEN];
        let amounts = Adjustment::ALL.iter().map(|k| k.of(self));
        let colours = self
            .duotone_dark
            .components
            .into_iter()
            .chain(self.duotone_light.components);
        let curves = std::iter::once(&self.curve)
            .chain(&self.curves)
            .flat_map(|c| std::iter::once(f32::from(c.len)).chain(c.points.into_iter().flatten()));
        let levels = self.levels.iter().flat_map(Levels::amounts);
        let balance = self.balance.into_iter().flatten();
        for (o, v) in out.iter_mut().zip(
            amounts
                .chain(colours)
                .chain(curves)
                .chain(levels)
                .chain(balance),
        ) {
            *o = v.to_bits();
        }
        out
    }

    /// The master curve's Levels: the five amounts the Adjustments tab shows as
    /// rows (black point, white point, midpoint, fade, dim).
    pub fn master_levels(&self) -> Levels {
        Levels {
            black_point: self.black_point,
            white_point: self.white_point,
            midpoint: self.midpoint,
            fade: self.fade,
            dim: self.dim,
        }
    }

    /// Write the master curve's Levels back into the five amounts.
    pub fn set_master_levels(&mut self, l: Levels) {
        self.black_point = l.black_point;
        self.white_point = l.white_point;
        self.midpoint = l.midpoint;
        self.fade = l.fade;
        self.dim = l.dim;
    }

    /// The master curve's ends on the Curves graph ([`Levels::ends`]).
    pub fn curve_ends(&self) -> ([f32; 2], [f32; 2]) {
        self.master_levels().ends()
    }

    /// The master midtone's gamma ([`Levels::midtone_exponent`]).
    pub fn midtone_exponent(&self) -> f32 {
        self.master_levels().midtone_exponent()
    }

    /// The master midtone triangle's input ([`Levels::midpoint_input`]).
    pub fn midpoint_input(&self) -> f32 {
        self.master_levels().midpoint_input()
    }

    /// The master [`Self::midpoint`] for a triangle at `x` ([`Levels::midpoint_at`]).
    pub fn midpoint_at(&self, x: f32) -> f32 {
        self.master_levels().midpoint_at(x)
    }

    /// A stored master inner point as the graph shows it ([`Levels::shown`]).
    pub fn curve_shown(&self, p: [f32; 2]) -> [f32; 2] {
        self.master_levels().shown(p)
    }

    /// A graph point as a master inner point stores it ([`Levels::stored`]).
    pub fn curve_stored(&self, p: [f32; 2]) -> [f32; 2] {
        self.master_levels().stored(p)
    }

    /// The master Curves stage alone at input `x` ([`Levels::at`]).
    pub fn curve_at(&self, x: f32) -> f32 {
        self.master_levels().at(&self.curve, x)
    }

    /// Channel `c`'s Curves stage at input `x` (red, green, blue): the master
    /// curve, then the channel's own placed by its own Levels, then its colour
    /// balance. The channel's table samples it after highlights and shadows.
    pub fn channel_at(&self, c: usize, x: f32) -> f32 {
        let master = self.curve_at(x);
        let own = self.levels[c].at(&self.curves[c], master);
        let shifts = BalanceTone::ALL.map(|t| self.balance[t.index()][c]);
        balance_shift(shifts, own)
    }

    /// The per-pixel function these numbers describe, or [`None`] when they
    /// describe the identity.
    ///
    /// **Two stages, the two SVG filter primitives that can say this exactly**: a
    /// 4×5 colour matrix and a per-channel transfer table. The SVG writer cannot
    /// invent arithmetic, so the pixel backends evaluate the same numbers.
    ///
    /// [`None`] for the neutral value **and for any amount outside its
    /// [`Adjustment::range`]**, including non-finite ones, or a non-finite duotone
    /// colour (§15 D538), or a curve point outside `0..=1` or out of order, or a
    /// channel's Levels amount outside its master namesake's range, or a balance
    /// amount outside `-1..=1`: `"exposure": 1000.0` makes every matrix
    /// coefficient `NaN`, and `"shadows": 2.0` makes [`Self::tone_tables`]
    /// non-monotonic. **Refused
    /// rather than clamped**, since clamping would make the file *draw* what it does
    /// not *say*; `an_impossible_value_is_refused_at_both_doors` asserts on
    /// `pipeline().is_none()` to tell the two apart.
    pub fn pipeline(&self) -> Option<AdjustPipeline> {
        if Adjustment::ALL.iter().any(|k| {
            let v = k.of(self);
            !v.is_finite() || !k.range().contains(&v)
        }) || !self.curve.is_usable()
            || !self.curves.iter().all(CurvePoints::is_usable)
            || !self.levels.iter().all(Levels::is_usable)
            || !self
                .balance
                .iter()
                .flatten()
                .all(|v| v.is_finite() && (-1.0..=1.0).contains(v))
        {
            return None;
        }
        let colours = [self.duotone_dark, self.duotone_light];
        if colours
            .iter()
            .any(|c| c.components.iter().any(|v| !v.is_finite()))
        {
            return None;
        }
        let matrix = self.matrix();
        // The result, not only the operands: finite duotone colours past ~1e38
        // overflow the composed matrix into infinities and NaN.
        if matrix.is_some_and(|m| m.iter().any(|v| !v.is_finite())) {
            return None;
        }
        let curve = self.tone_tables();
        (matrix.is_some() || curve.is_some()).then_some(AdjustPipeline { matrix, curve })
    }

    /// The colour matrix for the nine adjustments that are linear in the
    /// channels, or [`None`] when all nine are neutral.
    ///
    /// Composed light first (exposure and white balance), then colour (hue,
    /// saturation, greyscale), then the tone spread, then the two that replace
    /// colours outright (duotone, then invert), collapsing to one matrix and one
    /// filter primitive. Nothing is clamped between stages, as one SVG
    /// `feColorMatrix` cannot.
    fn matrix(&self) -> Option<[f32; 20]> {
        let (e, c, s) = (self.exposure, self.contrast, self.saturation);
        let (t, n) = (self.temperature, self.tint);
        let (h, g, inv, duo) = (self.hue, self.greyscale, self.invert, self.duotone);
        if [e, c, s, t, n, h, g, inv, duo].iter().all(|v| *v == 0.0) {
            return None;
        }
        // Exposure is stops, so a power of two; the white-balance axes are gentle
        // channel gains on top: ±0.3 on the axis's own channel and half that, the
        // other way, on the pair beside it, so tint does not read as brightness.
        let light = 2f32.powf(e);
        let gain = diagonal(
            light * (1.0 + 0.3 * t) * (1.0 + 0.15 * n),
            light * (1.0 - 0.3 * n),
            light * (1.0 - 0.3 * t) * (1.0 + 0.15 * n),
        );
        // Greyscale is saturation's own matrix run toward zero, so the two
        // multiply: full saturation at full greyscale is still grey.
        let colour = compose(
            &saturate((1.0 + s) * (1.0 - g)),
            &hue_rotate(h * std::f32::consts::PI),
        );
        // Contrast pivots on mid-grey: a scale plus the offset that holds 0.5 still.
        let kc = 1.0 + c;
        let mut contrast = diagonal(kc, kc, kc);
        for row in 0..3 {
            contrast[row * 5 + 4] = 0.5 * (1.0 - kc);
        }
        // Duotone blends each channel toward `dark + (light − dark)·luminance`.
        let mut duotone = diagonal(1.0 - duo, 1.0 - duo, 1.0 - duo);
        let (lo, hi) = (self.duotone_dark.components, self.duotone_light.components);
        for row in 0..3 {
            let span = duo * (hi[row] - lo[row]);
            for (col, l) in LUMINANCE.into_iter().enumerate() {
                duotone[row * 5 + col] += span * l;
            }
            duotone[row * 5 + 4] = duo * lo[row];
        }
        // Invert is `x ↦ i + (1 − 2i)·x`, so half way is flat grey.
        let mut invert = diagonal(1.0 - 2.0 * inv, 1.0 - 2.0 * inv, 1.0 - 2.0 * inv);
        for row in 0..3 {
            invert[row * 5 + 4] = inv;
        }
        let tone = compose(&contrast, &compose(&colour, &gain));
        Some(compose(&invert, &compose(&duotone, &tone)))
    }

    /// The three tone tables, red, green and blue, sampled at [`TONE_STEPS`]
    /// points, or [`None`] when every tone amount is neutral and every curve
    /// straight.
    ///
    /// Highlights and shadows first, then the Curves stage on each channel
    /// ([`Self::channel_at`]: the master curve with its Levels ends and midtone,
    /// the channel's own curve, its colour balance). With everything after the
    /// first stage at rest it is exactly the identity, so a highlights-and-shadows
    /// table is the one it always was, the same on all three channels.
    ///
    /// **Highlights and shadows are weighted so that each leaves the other end
    /// alone** — `(1−v)²` for the shadows and `v²` for the highlights — and the
    /// ±0.4 strength is the largest that keeps the curve monotonic at both ends
    /// (the derivative of `v + a(1−v)²` at `v = 0` is `1 − 2a`).
    fn tone_tables(&self) -> Option<[[f32; TONE_STEPS]; 3]> {
        let (h, s) = (self.highlights, self.shadows);
        let ends = [
            self.black_point,
            self.white_point,
            self.fade,
            self.midpoint,
            self.dim,
        ];
        if h == 0.0
            && s == 0.0
            && ends == [0.0; 5]
            && self.curve.is_empty()
            && curves_straight(&self.curves)
            && levels_neutral(&self.levels)
            && balance_neutral(&self.balance)
        {
            return None;
        }
        let mut tables = [[0.0f32; TONE_STEPS]; 3];
        for i in 0..TONE_STEPS {
            let v = i as f32 / (TONE_STEPS - 1) as f32;
            let lifted = (v + 0.4 * s * (1.0 - v) * (1.0 - v) + 0.4 * h * v * v).clamp(0.0, 1.0);
            for (c, table) in tables.iter_mut().enumerate() {
                table[i] = self.channel_at(c, lifted);
            }
        }
        Some(tables)
    }

    /// Red's table, which the tests of the master stages read: the three agree
    /// while no channel curve or balance amount moves.
    #[cfg(test)]
    fn tone_table(&self) -> Option<[f32; TONE_STEPS]> {
        self.tone_tables().map(|t| t[0])
    }
}

pub use crate::color_matrix::LUMINANCE;
use crate::color_matrix::{compose, diagonal, hue_rotate, saturate};

/// What [`ImageAdjust`] resolves to: the per-pixel function, in the one shape all
/// three writers can say (§15 D179).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdjustPipeline {
    /// A 4×5 colour matrix over straight-alpha sRGB, row-major, as
    /// `feColorMatrix type="matrix"` takes it.
    pub matrix: Option<[f32; 20]>,
    /// [`TONE_STEPS`]-point transfer tables for R, G and B, in that order,
    /// applied **after** the matrix (`feComponentTransfer type="table"`, one
    /// `feFuncR/G/B` each).
    pub curve: Option<[[f32; TONE_STEPS]; 3]>,
}

impl AdjustPipeline {
    /// One pixel through the pipeline: straight-alpha sRGB in `0..=1`, in and out.
    ///
    /// **The order matters, and the clamp is stated twice on purpose.** SVG cuts
    /// each primitive's result to `0..=1`; the bound is written here *and* inside
    /// [`transfer`]. Removing both lets an overshooting matrix make the lerp
    /// extrapolate off the curve (`the_matrix_runs_before_the_tone_curve`).
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut v = rgb;
        if let Some(m) = &self.matrix {
            let [r, g, b] = v;
            v = [0, 1, 2].map(|row| {
                (m[row * 5] * r + m[row * 5 + 1] * g + m[row * 5 + 2] * b + m[row * 5 + 4])
                    .clamp(0.0, 1.0)
            });
        }
        if let Some(c) = &self.curve {
            v = [0, 1, 2].map(|ch| transfer(&c[ch], v[ch]));
        }
        v
    }
}

/// SVG's `feComponentTransfer type="table"`, to the letter: `n` values spanning
/// `0..=1`, linearly interpolated. The seam where canvas and export must agree —
/// see [`TONE_STEPS`].
pub fn transfer(table: &[f32], v: f32) -> f32 {
    if table.is_empty() {
        return v;
    }
    if table.len() == 1 {
        return table[0];
    }
    let v = v.clamp(0.0, 1.0);
    let n = table.len() - 1;
    // The spec's indexing: `k = floor(v·n)`, held at `n−1` so `v = 1` uses the last pair.
    let k = ((v * n as f32) as usize).min(n - 1);
    let t = v * n as f32 - k as f32;
    table[k] + t * (table[k + 1] - table[k])
}

/// One of the amounts, named, so the panel draws them from one list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adjustment {
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    WhitePoint,
    Midpoint,
    BlackPoint,
    Saturation,
    Temperature,
    Tint,
    Hue,
    Fade,
    Dim,
    Greyscale,
    Invert,
    Duotone,
}

/// The folds the amounts are grouped under, in [`Adjustment::ALL`]'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdjustSection {
    /// What a photograph needs most often: exposure and the tones.
    Light,
    Colour,
    /// Colour balance: no [`Adjustment`] of its own, its nine amounts are
    /// [`ImageAdjust::balance`].
    Balance,
    /// The amounts that restyle a picture rather than repair it.
    Looks,
}

impl AdjustSection {
    pub const ALL: [AdjustSection; 4] = [Self::Light, Self::Colour, Self::Balance, Self::Looks];

    /// The fold's heading.
    pub fn title(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Colour => "Colour",
            Self::Balance => "Balance",
            Self::Looks => "Looks",
        }
    }

    /// This section's amounts, in [`Adjustment::ALL`]'s order.
    pub fn members(self) -> impl Iterator<Item = Adjustment> {
        Adjustment::ALL
            .into_iter()
            .filter(move |k| k.section() == self)
    }

    /// How many of this section's amounts are away from rest on `a`.
    pub fn moved(self, a: &ImageAdjust) -> usize {
        match self {
            Self::Balance => a.balance_moved(),
            _ => self.members().filter(|k| k.of(a) != 0.0).count(),
        }
    }
}

impl Adjustment {
    /// Every amount, in the order the panel, the file and the MCP list read them:
    /// grouped by [`AdjustSection`].
    pub const ALL: [Adjustment; 16] = [
        Self::Exposure,
        Self::Contrast,
        Self::Highlights,
        Self::Shadows,
        Self::WhitePoint,
        Self::Midpoint,
        Self::BlackPoint,
        Self::Saturation,
        Self::Temperature,
        Self::Tint,
        Self::Hue,
        Self::Fade,
        Self::Dim,
        Self::Greyscale,
        Self::Invert,
        Self::Duotone,
    ];

    /// The fold this amount is drawn under.
    pub fn section(self) -> AdjustSection {
        match self {
            Self::Exposure
            | Self::Contrast
            | Self::Highlights
            | Self::Shadows
            | Self::WhitePoint
            | Self::Midpoint
            | Self::BlackPoint => AdjustSection::Light,
            Self::Saturation | Self::Temperature | Self::Tint | Self::Hue => AdjustSection::Colour,
            Self::Fade | Self::Dim | Self::Greyscale | Self::Invert | Self::Duotone => {
                AdjustSection::Looks
            }
        }
    }

    /// The word the control carries (no icon set has this many distinguishable glyphs).
    pub fn label(self) -> &'static str {
        match self {
            Self::Exposure => "Exposure",
            Self::Contrast => "Contrast",
            Self::Highlights => "Highlights",
            Self::Shadows => "Shadows",
            Self::WhitePoint => "White point",
            Self::Midpoint => "Midpoint",
            Self::BlackPoint => "Black point",
            Self::Saturation => "Saturation",
            Self::Temperature => "Temperature",
            Self::Tint => "Tint",
            Self::Hue => "Hue",
            Self::Fade => "Fade",
            Self::Dim => "Dim",
            Self::Greyscale => "Greyscale",
            Self::Invert => "Invert",
            Self::Duotone => "Duotone",
        }
    }

    /// The amount's key in the file, which the snapshot's `adjust` map uses too.
    pub fn key(self) -> &'static str {
        match self {
            Self::Exposure => "exposure",
            Self::Contrast => "contrast",
            Self::Highlights => "highlights",
            Self::Shadows => "shadows",
            Self::WhitePoint => "white_point",
            Self::Midpoint => "midpoint",
            Self::BlackPoint => "black_point",
            Self::Saturation => "saturation",
            Self::Temperature => "temperature",
            Self::Tint => "tint",
            Self::Hue => "hue",
            Self::Fade => "fade",
            Self::Dim => "dim",
            Self::Greyscale => "greyscale",
            Self::Invert => "invert",
            Self::Duotone => "duotone",
        }
    }

    /// What each end of the slider does, for the control's tooltip.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Exposure => "Stops of light: −100 halves it, +100 doubles it",
            Self::Contrast => "Spread the tones about mid-grey, or flatten them",
            Self::Saturation => "−100 is greyscale; +100 is twice as colourful",
            Self::Temperature => "Warmer to the right, cooler to the left",
            Self::Tint => "Magenta to the right, green to the left",
            Self::Highlights => "Lift or recover the bright end, leaving the dark end",
            Self::Shadows => "Lift or deepen the dark end, leaving the bright end",
            Self::WhitePoint => "Turn the lightest tones white",
            Self::Midpoint => {
                "Brightens or darkens the middle tones, leaving black and white where they are"
            }
            Self::BlackPoint => "Turn the darkest tones black",
            Self::Hue => "Turn every colour round the wheel, up to half a turn either way",
            Self::Fade => "Lift black towards grey, for a muted print",
            Self::Dim => "What white becomes: higher turns the brightest parts grey",
            Self::Greyscale => "Drain the colour; 100 is grey",
            Self::Invert => "Swap light for dark; 50 is flat grey, 100 the negative",
            Self::Duotone => "Map the tones onto two colours, dark to light",
        }
    }

    /// The values the model holds: `-1..=1` for the offsets either way, `0..=1`
    /// for the amounts with no opposite (the two points, fade, dim, greyscale,
    /// invert, duotone).
    pub fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::WhitePoint
            | Self::BlackPoint
            | Self::Fade
            | Self::Dim
            | Self::Greyscale
            | Self::Invert
            | Self::Duotone => 0.0..=1.0,
            _ => -1.0..=1.0,
        }
    }

    /// What the panel shows at the model's `1.0`: a percentage, except hue's
    /// half turn, which reads in degrees.
    pub fn shown_scale(self) -> f64 {
        match self {
            Self::Hue => 180.0,
            _ => 100.0,
        }
    }

    pub fn of(self, a: &ImageAdjust) -> f32 {
        match self {
            Self::Exposure => a.exposure,
            Self::Contrast => a.contrast,
            Self::Saturation => a.saturation,
            Self::Temperature => a.temperature,
            Self::Tint => a.tint,
            Self::Highlights => a.highlights,
            Self::Shadows => a.shadows,
            Self::WhitePoint => a.white_point,
            Self::Midpoint => a.midpoint,
            Self::BlackPoint => a.black_point,
            Self::Hue => a.hue,
            Self::Fade => a.fade,
            Self::Dim => a.dim,
            Self::Greyscale => a.greyscale,
            Self::Invert => a.invert,
            Self::Duotone => a.duotone,
        }
    }

    /// Write one amount, held inside [`Self::range`].
    ///
    /// **Clamped here rather than at the control**: a range the model does not
    /// enforce is a range a hand-edited file ignores, and the tone curve's
    /// monotonicity argument only holds inside it.
    pub fn set(self, a: &mut ImageAdjust, v: f32) {
        let r = self.range();
        let v = if v.is_finite() {
            v.clamp(*r.start(), *r.end())
        } else {
            0.0
        };
        match self {
            Self::Exposure => a.exposure = v,
            Self::Contrast => a.contrast = v,
            Self::Saturation => a.saturation = v,
            Self::Temperature => a.temperature = v,
            Self::Tint => a.tint = v,
            Self::Highlights => a.highlights = v,
            Self::Shadows => a.shadows = v,
            Self::WhitePoint => a.white_point = v,
            Self::Midpoint => a.midpoint = v,
            Self::BlackPoint => a.black_point = v,
            Self::Hue => a.hue = v,
            Self::Fade => a.fade = v,
            Self::Dim => a.dim = v,
            Self::Greyscale => a.greyscale = v,
            Self::Invert => a.invert = v,
            Self::Duotone => a.duotone = v,
        }
    }
}

/// Which of duotone's two colours a control edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuotoneEnd {
    Dark,
    Light,
}

impl DuotoneEnd {
    pub const BOTH: [DuotoneEnd; 2] = [Self::Dark, Self::Light];

    pub fn of(self, a: &ImageAdjust) -> Color {
        match self {
            Self::Dark => a.duotone_dark,
            Self::Light => a.duotone_light,
        }
    }

    pub fn set(self, a: &mut ImageAdjust, c: Color) {
        match self {
            Self::Dark => a.duotone_dark = c,
            Self::Light => a.duotone_light = c,
        }
    }
}

#[cfg(test)]
mod adjust_tests {
    use super::*;

    fn adjusted(set: impl FnOnce(&mut ImageAdjust)) -> AdjustPipeline {
        let mut a = ImageAdjust::NEUTRAL;
        set(&mut a);
        a.pipeline().expect("a moved slider describes a pipeline")
    }

    /// A pixel put through the pipeline, as bytes.
    fn through(p: &AdjustPipeline, rgb: [u8; 3]) -> [u8; 3] {
        p.apply(rgb.map(|c| c as f32 / 255.0))
            .map(|c| (c * 255.0 + 0.5) as u8)
    }

    /// The neutral value is no pipeline and writes no bytes (§5.11), and a moved
    /// slider does reach the file. The halves fail separately: `Some` for the
    /// identity costs every image a second buffer.
    #[test]
    fn a_neutral_adjustment_is_no_pipeline_and_no_bytes() {
        assert!(ImageAdjust::NEUTRAL.pipeline().is_none());
        assert!(ImageAdjust::default().is_default());

        let brush = image_brush(ImageId("abc123".into()));
        let json = serde_json::to_string(&brush).expect("serializes");
        assert!(
            !json.contains("adjust"),
            "an untouched picture must write no adjustment at all, got {json}"
        );

        let mut moved = image_brush(ImageId("abc123".into()));
        let Brush::Image(img) = &mut moved else {
            unreachable!("image_brush builds an image brush")
        };
        img.image.adjust.exposure = 0.25;
        let json = serde_json::to_string(&moved).expect("serializes");
        assert!(
            json.contains(r#""adjust":{"exposure":0.25}"#),
            "only the moved slider is written, got {json}"
        );
        let back: Brush = serde_json::from_str(&json).expect("round trips");
        assert_eq!(back, moved);
    }

    /// Each of the seven does what its word says, asserted on pixels. Mid-grey
    /// probes the light sliders; saturation needs a saturated colour, since a grey
    /// stays grey whichever way the coefficients went.
    #[test]
    fn every_slider_moves_the_picture_the_way_its_word_says() {
        let grey = [128u8, 128, 128];
        let sky = [60u8, 120, 200];

        let up = through(&adjusted(|a| a.exposure = 0.5), grey);
        let down = through(&adjusted(|a| a.exposure = -0.5), grey);
        assert!(
            up[0] > 160 && down[0] < 100,
            "exposure is stops of light: {up:?} up, {down:?} down"
        );

        // Two levels: a probe at mid-grey would pass a version that did nothing.
        let hi = through(&adjusted(|a| a.contrast = 0.5), [180, 180, 180]);
        let lo = through(&adjusted(|a| a.contrast = 0.5), [80, 80, 80]);
        assert!(
            hi[0] > 190 && lo[0] < 70,
            "contrast spreads about mid-grey: {hi:?} and {lo:?}"
        );

        let flat = through(&adjusted(|a| a.saturation = -1.0), sky);
        assert!(
            flat[0] == flat[1] && flat[1] == flat[2],
            "full desaturation is grey, got {flat:?}"
        );
        let loud = through(&adjusted(|a| a.saturation = 1.0), sky);
        let spread = |c: [u8; 3]| c.iter().max().unwrap() - c.iter().min().unwrap();
        assert!(
            spread(loud) > spread(sky),
            "saturation widens the channels: {loud:?} against {sky:?}"
        );

        let warm = through(&adjusted(|a| a.temperature = 1.0), grey);
        let cool = through(&adjusted(|a| a.temperature = -1.0), grey);
        assert!(
            warm[0] > warm[2] && cool[2] > cool[0],
            "temperature trades red against blue: {warm:?} warm, {cool:?} cool"
        );

        let magenta = through(&adjusted(|a| a.tint = 1.0), grey);
        let green = through(&adjusted(|a| a.tint = -1.0), grey);
        assert!(
            magenta[1] < magenta[0] && green[1] > green[0],
            "tint trades green against magenta: {magenta:?} and {green:?}"
        );
    }

    /// Hue, greyscale, invert and duotone each do what their word says, on pixels.
    /// Duotone's ends are probed at black and white, the two points its colours
    /// must land on exactly.
    #[test]
    fn the_colour_replacing_sliders_do_what_their_words_say() {
        let red = [200u8, 40, 40];
        let turned = through(&adjusted(|a| a.hue = 1.0), red);
        assert!(
            turned[0] < turned[1] && turned[0] < turned[2],
            "half a turn takes red to cyan: {turned:?}"
        );
        let back = through(&adjusted(|a| a.hue = -1.0), red);
        assert_eq!(turned, back, "half a turn either way is the same place");
        // A third of a turn tells the directions apart: red goes to green forward.
        let third = through(&adjusted(|a| a.hue = 2.0 / 3.0), red);
        assert!(
            third[1] > third[0] && third[1] > third[2],
            "+120° takes red toward green, as CSS's hue-rotate does: {third:?}"
        );

        let grey = through(&adjusted(|a| a.greyscale = 1.0), [60, 120, 200]);
        assert!(
            grey[0] == grey[1] && grey[1] == grey[2],
            "full greyscale is grey, got {grey:?}"
        );
        // Greyscale multiplies saturation rather than adding to it.
        let still_grey = through(
            &adjusted(|a| {
                a.greyscale = 1.0;
                a.saturation = 1.0;
            }),
            [60, 120, 200],
        );
        assert_eq!(still_grey, grey, "saturation cannot bring colour back");

        let negative = through(&adjusted(|a| a.invert = 1.0), [10, 100, 250]);
        assert_eq!(negative, [245, 155, 5], "full invert is the negative");
        let flat = through(&adjusted(|a| a.invert = 0.5), [10, 100, 250]);
        assert!(
            flat.iter().all(|c| c.abs_diff(128) <= 1),
            "half way is flat grey, got {flat:?}"
        );

        let duo = adjusted(|a| {
            a.duotone = 1.0;
            a.duotone_dark = Color::from_rgb8(20, 30, 90);
            a.duotone_light = Color::from_rgb8(250, 200, 100);
        });
        assert_eq!(
            through(&duo, [0, 0, 0]),
            [20, 30, 90],
            "black is the dark end"
        );
        assert_eq!(
            through(&duo, [255, 255, 255]),
            [250, 200, 100],
            "white is the light end"
        );
        // A red and a green of one luminance land on one colour.
        let a = through(&duo, [255, 0, 0]);
        let b = through(&duo, [0, 0, 255]);
        assert!(
            a[0] > b[0],
            "duotone orders by luminance: {a:?} against {b:?}"
        );
    }

    /// Picked duotone colours are kept in the file at amount zero, and a missing
    /// key reads back as the default colour.
    #[test]
    fn duotone_colours_round_trip_without_the_amount() {
        let mut a = ImageAdjust::NEUTRAL;
        assert_eq!(serde_json::to_string(&a).unwrap(), "{}");
        a.duotone_light = Color::from_rgb8(1, 2, 3);
        assert!(!a.is_default(), "a picked colour is something to keep");
        assert!(
            a.pipeline().is_none(),
            "but it draws nothing at amount zero"
        );
        let back: ImageAdjust = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(back, a);
        let old: ImageAdjust = serde_json::from_str(r#"{"exposure":0.5}"#).unwrap();
        assert_eq!(old.duotone_dark, DUOTONE_DARK);
    }

    /// Duotone colours finite on their own but past what the matrix can hold
    /// are refused, not handed on as NaN; large ones the matrix holds still draw.
    /// flip: `pipeline` without its result check → fails at "refused".
    #[test]
    fn a_duotone_that_overflows_the_matrix_is_refused() {
        let mut a = ImageAdjust::NEUTRAL;
        a.duotone = 1.0;
        a.duotone_dark = Color::new([-3e38, 0.0, 0.0, 1.0]);
        a.duotone_light = Color::new([3e38, 0.0, 0.0, 1.0]);
        assert!(!a.is_default());
        assert!(a.pipeline().is_none(), "refused");
        a.duotone_dark = Color::new([-40_000.0, 0.0, 0.0, 1.0]);
        a.duotone_light = Color::new([40_000.0, 0.0, 0.0, 1.0]);
        assert!(a.pipeline().is_some(), "the control draws");
    }

    /// Highlights and shadows each leave the other end of the range alone; the
    /// far end is the probe that fails a version lifting the whole curve. Black and
    /// white are fixed points to the byte (weights `(1−v)²` and `v²`).
    #[test]
    fn each_end_of_the_tone_curve_moves_alone() {
        for (name, set) in [
            (
                "shadows",
                (|a: &mut ImageAdjust| a.shadows = 1.0) as fn(&mut ImageAdjust),
            ),
            ("highlights", |a: &mut ImageAdjust| a.highlights = 1.0),
        ] {
            let p = adjusted(set);
            let dark = through(&p, [40, 40, 40]);
            let light = through(&p, [215, 215, 215]);
            let (near, far) = match name {
                "shadows" => (dark[0], light[0]),
                _ => (light[0], dark[0]),
            };
            let (started_near, started_far) = match name {
                "shadows" => (40u8, 215u8),
                _ => (215u8, 40u8),
            };
            assert!(
                near > started_near + 20,
                "{name} must lift the end it names: {near} from {started_near}"
            );
            assert!(
                far.abs_diff(started_far) < 12,
                "{name} must leave the other end alone: {far} from {started_far}"
            );
        }
        // Shadows cannot touch white, highlights cannot touch black.
        for (name, set, fixed, at) in [
            (
                "shadows",
                (|a: &mut ImageAdjust| a.shadows = -1.0) as fn(&mut ImageAdjust),
                255u8,
                "white",
            ),
            (
                "highlights",
                |a: &mut ImageAdjust| a.highlights = -1.0,
                0,
                "black",
            ),
        ] {
            let p = adjusted(set);
            assert_eq!(
                through(&p, [fixed; 3]),
                [fixed; 3],
                "{name} must leave {at} exactly where it is"
            );
        }
    }

    /// The tone curve never doubles back at either extreme of either slider.
    ///
    /// flip: raising the ±0.4 strength to 0.55 in `ImageAdjust::tone_tables` → the
    /// shadow arm fails the monotonic assertion.
    #[test]
    fn the_tone_curve_is_monotonic_at_every_extreme() {
        for (h, s) in [
            (1.0, 0.0),
            (-1.0, 0.0),
            (0.0, 1.0),
            (0.0, -1.0),
            (1.0, -1.0),
        ] {
            let mut a = ImageAdjust::NEUTRAL;
            a.highlights = h;
            a.shadows = s;
            let table = a.tone_table().expect("a moved end has a curve");
            for pair in table.windows(2) {
                assert!(
                    pair[1] >= pair[0] - 1e-6,
                    "the curve fell back at ({h}, {s}): {:?} then {:?}",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    /// Contrast pivots on mid-grey. A bare diagonal scale with no offset spreads
    /// the tones the same at the top of the range and darkens the whole picture;
    /// only the fixed point catches it.
    #[test]
    fn contrast_holds_mid_grey_still() {
        for c in [-0.75, -0.25, 0.25, 0.9] {
            let p = adjusted(|a| a.contrast = c);
            let mid = p.apply([0.5, 0.5, 0.5]);
            assert!(
                (mid[0] - 0.5).abs() < 1e-5,
                "contrast {c} moved mid-grey to {}",
                mid[0]
            );
        }
    }

    /// A table is read the way SVG reads one (see `TONE_STEPS`): `v = 1` uses the
    /// last pair rather than indexing off the end, and a value between two samples
    /// interpolates rather than snaps.
    #[test]
    fn a_transfer_table_is_read_by_svgs_own_rule() {
        let table = [0.0f32, 0.5, 1.0];
        assert!((transfer(&table, 0.0) - 0.0).abs() < 1e-6);
        assert!(
            (transfer(&table, 1.0) - 1.0).abs() < 1e-6,
            "v = 1 reads the last value"
        );
        assert!(
            (transfer(&table, 0.25) - 0.25).abs() < 1e-6,
            "a value between two samples interpolates, it does not snap"
        );
        assert!((transfer(&table, 0.75) - 0.75).abs() < 1e-6);
        assert_eq!(transfer(&[], 0.3), 0.3);
        assert_eq!(transfer(&[0.2], 0.9), 0.2);
    }

    /// The matrix runs first and the tone curve reads its clamped result. The
    /// probe is a pixel the matrix pushes past white: 0.9 doubled is 1.8, cut to
    /// 1.0, and `v + 0.4·(−1)·v²` at 1.0 is 0.6 (the other order gives a blown
    /// 1.0). Both are plausible pictures, so the number is asserted.
    #[test]
    fn the_matrix_runs_before_the_tone_curve() {
        let mut a = ImageAdjust::NEUTRAL;
        a.exposure = 1.0;
        a.highlights = -1.0;
        let p = a.pipeline().expect("two moved sliders");
        let hot = p.apply([0.9, 0.9, 0.9]);
        assert!(
            (hot[0] - 0.6).abs() < 1e-5,
            "the stages ran in the wrong order, or the overshoot reached the \
             curve unclamped: {} rather than 0.6",
            hot[0]
        );
    }

    /// An impossible value is refused at both doors: `Adjustment::set` (the
    /// panel's, which clamps) and `ImageAdjust::pipeline` (a hand-edited file's)
    /// — §15 D538. A clamping `pipeline` would pass `is_some()` and draw a picture
    /// the file does not describe, so `is_default()` is asserted false too.
    #[test]
    fn an_impossible_value_is_refused_at_both_doors() {
        let mut a = ImageAdjust::NEUTRAL;
        Adjustment::Exposure.set(&mut a, 12.0);
        assert_eq!(a.exposure, 1.0, "written values are held inside the range");
        Adjustment::Exposure.set(&mut a, f32::NAN);
        assert_eq!(
            a.exposure, 0.0,
            "and a non-number resets rather than sticks"
        );

        let hand_edited = ImageAdjust {
            contrast: f32::NAN,
            ..ImageAdjust::NEUTRAL
        };
        assert!(
            hand_edited.pipeline().is_none(),
            "a file carrying a NaN must draw the picture, not a hole"
        );
        assert!(
            !hand_edited.is_default(),
            "and it is not the neutral value, so it is not silently written away"
        );

        // Finite but out of range, so a bare finiteness guard passes both.
        for (label, a) in [
            (
                "exposure 1000: 2f32.powf(1000) is inf, and inf * 0.0 makes all \
                 twenty matrix coefficients NaN — every pixel renders black",
                ImageAdjust {
                    exposure: 1000.0,
                    ..ImageAdjust::NEUTRAL
                },
            ),
            (
                "shadows 2.0: the tone curve doubles back at 12 of its 32 steps, \
                 so source black comes out lighter than source mid-grey",
                ImageAdjust {
                    shadows: 2.0,
                    ..ImageAdjust::NEUTRAL
                },
            ),
            (
                "invert -1.0: one-sided, so a negative would brighten past white",
                ImageAdjust {
                    invert: -1.0,
                    ..ImageAdjust::NEUTRAL
                },
            ),
        ] {
            assert!(a.pipeline().is_none(), "{label}");
            assert!(
                !a.is_default(),
                "{label} — and refusing must not make it look neutral"
            );
        }

        // Controls at both ends: `(-1.0..1.0)` or `(0.0..=1.0)` would pass the above.
        for v in [-1.0f32, 1.0, 0.5, -0.5] {
            let a = ImageAdjust {
                exposure: v,
                ..ImageAdjust::NEUTRAL
            };
            assert!(
                a.pipeline().is_some(),
                "control: {v} is inside the range `set` clamps to and must draw"
            );
        }
    }

    /// `Adjustment::ALL` covers every field of `ImageAdjust`.
    #[test]
    fn the_list_of_adjustments_covers_the_whole_struct() {
        let mut a = ImageAdjust::NEUTRAL;
        for (i, k) in Adjustment::ALL.iter().enumerate() {
            k.set(&mut a, (i + 1) as f32 / 10.0);
        }
        assert!(!a.is_default());
        for k in Adjustment::ALL {
            assert!(k.of(&a) != 0.0, "{} is not in ALL", k.label());
        }
        a.reset();
        assert_eq!(a, ImageAdjust::NEUTRAL, "reset puts every amount back");
        assert!(a.is_default());
    }

    /// The input of table sample `i`.
    fn at(i: usize) -> f32 {
        i as f32 / (TONE_STEPS - 1) as f32
    }

    /// Black point 14, white point 20 and fade 30 do what the card's words say,
    /// read off the table the SVG writer writes.
    ///
    #[test]
    fn the_three_tone_rows_do_what_their_words_say() {
        let black = ImageAdjust {
            black_point: 0.14,
            ..ImageAdjust::NEUTRAL
        };
        let table = black.tone_table().expect("a black point is a table");
        for (i, v) in table.iter().enumerate() {
            if at(i) <= 0.14 {
                assert_eq!(*v, 0.0, "input under 14% maps to black, not {v} at {i}");
            } else {
                assert!(*v > 0.0, "input over 14% keeps a tone, at {i}");
            }
        }
        assert_eq!(table[TONE_STEPS - 1], 1.0, "and white stays white");

        let white = ImageAdjust {
            white_point: 0.2,
            ..ImageAdjust::NEUTRAL
        };
        let table = white.tone_table().expect("a white point is a table");
        for (i, v) in table.iter().enumerate() {
            if at(i) >= 0.8 {
                assert_eq!(*v, 1.0, "input over 80% maps to white, not {v} at {i}");
            } else {
                assert!(*v < 1.0, "input under 80% stays below white, at {i}");
            }
        }
        assert_eq!(table[0], 0.0, "and black stays black");

        let fade = ImageAdjust {
            fade: 0.3,
            ..ImageAdjust::NEUTRAL
        };
        let table = fade.tone_table().expect("fade is a table");
        assert!((table[0] - 0.3).abs() < 1e-6, "black lifts to 30% grey");
        assert_eq!(table[TONE_STEPS - 1], 1.0, "white stays");
        assert!(
            (table[TONE_STEPS / 2] - 0.65).abs() < 1e-6,
            "and the tones between lift in proportion: {}",
            table[TONE_STEPS / 2]
        );
    }

    /// With the ends at rest and no inner points, the Curves stage is exactly the
    /// identity, so a highlights-and-shadows table is byte for byte what it was
    /// before the ends existed.
    #[test]
    fn resting_ends_leave_the_highlights_and_shadows_table_alone() {
        let a = ImageAdjust {
            highlights: 0.6,
            shadows: -0.3,
            ..ImageAdjust::NEUTRAL
        };
        let table = a.tone_table().expect("two moved sliders");
        for (i, v) in table.iter().enumerate() {
            let x = at(i);
            let old = (x + 0.4 * -0.3 * (1.0 - x) * (1.0 - x) + 0.4 * 0.6 * x * x).clamp(0.0, 1.0);
            assert_eq!(v.to_bits(), old.to_bits(), "sample {i} moved");
        }
    }

    /// The curve passes through each inner point where the graph shows it, a
    /// rising run of points draws a rising table, and a zigzag never overshoots
    /// the points either side of a span.
    ///
    /// flip: dropping the radius-3 bound in `CurvePoints::eval` → fails at
    /// "never turns back" on the steep run.
    #[test]
    fn the_curve_passes_through_its_points_and_never_turns_back() {
        let mut a = ImageAdjust {
            black_point: 0.1,
            white_point: 0.05,
            fade: 0.2,
            ..ImageAdjust::NEUTRAL
        };
        for p in [[0.2, 0.1], [0.25, 0.9], [0.3, 0.92], [0.8, 0.95]] {
            a.curve.insert(p).expect("room for four");
        }
        for p in a.curve.as_slice() {
            let [x, y] = a.curve_shown(*p);
            assert!(
                (a.curve_at(x) - y).abs() < 1e-5,
                "the curve misses the point it shows at ({x}, {y}): {}",
                a.curve_at(x)
            );
        }
        let table = a.pipeline().and_then(|p| p.curve).expect("a curve draws")[0];
        for w in table.windows(2) {
            assert!(w[1] >= w[0] - 1e-6, "the curve never turns back: {table:?}");
        }
        let fine: Vec<f32> = (0..=1000).map(|i| a.curve_at(i as f32 / 1000.0)).collect();
        for w in fine.windows(2) {
            assert!(
                w[1] >= w[0] - 1e-6,
                "the curve never turns back, sampled finely"
            );
        }

        let mut zig = ImageAdjust::NEUTRAL;
        zig.curve.insert([0.3, 0.8]);
        zig.curve.insert([0.6, 0.2]);
        let knots: [[f32; 2]; 4] = [[0.0, 0.0], [0.3, 0.8], [0.6, 0.2], [1.0, 1.0]];
        for span in knots.windows(2) {
            let (lo, hi) = (span[0][1].min(span[1][1]), span[0][1].max(span[1][1]));
            for i in 0..=100 {
                let x = span[0][0] + (span[1][0] - span[0][0]) * i as f32 / 100.0;
                let y = zig.curve_at(x);
                assert!(
                    y >= lo - 1e-6 && y <= hi + 1e-6,
                    "the curve overshoots its points at {x}: {y} outside {lo}..{hi}"
                );
            }
        }
    }

    /// An inner point is stored between the ends, so moving an end carries it and
    /// the graph's position converts back to what is stored.
    #[test]
    fn the_ends_carry_the_inner_points() {
        let mut a = ImageAdjust {
            black_point: 0.2,
            white_point: 0.2,
            fade: 0.1,
            ..ImageAdjust::NEUTRAL
        };
        a.curve.insert([0.5, 0.5]);
        let shown = a.curve_shown([0.5, 0.5]);
        assert!((shown[0] - 0.5).abs() < 1e-6 && (shown[1] - 0.55).abs() < 1e-6);
        let back = a.curve_stored(shown);
        assert!((back[0] - 0.5).abs() < 1e-6 && (back[1] - 0.5).abs() < 1e-6);
        a.black_point = 0.4;
        assert!(
            (a.curve_shown([0.5, 0.5])[0] - 0.6).abs() < 1e-6,
            "the point moves with the black end"
        );
    }

    /// The new amounts and the curve are additive in the file: absent at rest,
    /// round-tripped when moved, and a curve longer than the model holds is
    /// refused at parse rather than cut.
    #[test]
    fn tone_rows_and_curve_points_round_trip() {
        let mut a = ImageAdjust {
            white_point: 0.2,
            black_point: 0.14,
            fade: 0.3,
            ..ImageAdjust::NEUTRAL
        };
        a.curve.insert([0.25, 0.4]);
        a.curve.insert([0.75, 0.7]);
        let json = serde_json::to_string(&a).unwrap();
        assert!(
            json.contains(r#""curve":[[0.25,0.4],[0.75,0.7]]"#),
            "the points are a list of pairs, got {json}"
        );
        let back: ImageAdjust = serde_json::from_str(&json).unwrap();
        assert_eq!(back, a);
        assert_eq!(
            serde_json::to_string(&ImageAdjust::NEUTRAL).unwrap(),
            "{}",
            "nothing at rest is written"
        );
        let nine = format!(
            r#"{{"curve":{}}}"#,
            serde_json::to_string(&[[0.5f32, 0.5]; 9]).unwrap()
        );
        assert!(
            serde_json::from_str::<ImageAdjust>(&nine).is_err(),
            "nine points is more than the curve holds"
        );
        let eight = format!(
            r#"{{"curve":{}}}"#,
            serde_json::to_string(&[[0.5f32, 0.5]; 8]).unwrap()
        );
        assert!(
            serde_json::from_str::<ImageAdjust>(&eight).is_ok(),
            "control: eight parse (and are refused later, being out of order)"
        );
    }

    /// A curve the file says but the model cannot draw is refused by `pipeline`,
    /// as an out-of-range amount is, and is still not the neutral value.
    ///
    /// flip: `CurvePoints::is_usable` returning `true` → fails at the first arm.
    #[test]
    fn an_impossible_curve_is_refused() {
        for (label, points) in [
            ("an input past white", vec![[1.2f32, 0.5]]),
            ("an output under black", vec![[0.5, -0.1]]),
            ("a point on the black end", vec![[0.0, 0.3]]),
            ("inputs out of order", vec![[0.6, 0.5], [0.4, 0.5]]),
            ("two points at one input", vec![[0.4, 0.5], [0.4, 0.6]]),
            ("a NaN", vec![[f32::NAN, 0.5]]),
        ] {
            let a = ImageAdjust {
                curve: CurvePoints::try_from(points).unwrap(),
                ..ImageAdjust::NEUTRAL
            };
            assert!(a.pipeline().is_none(), "{label}");
            assert!(!a.is_default(), "{label} — and is not neutral");
        }
        let fine = ImageAdjust {
            curve: CurvePoints::try_from(vec![[0.4f32, 0.5], [0.6, 0.5]]).unwrap(),
            ..ImageAdjust::NEUTRAL
        };
        assert!(fine.pipeline().is_some(), "control: an ordered pair draws");
    }

    /// Inserting keeps the points in input order and stops at eight; removing
    /// closes the gap and leaves the tail zero, so equal curves compare equal.
    #[test]
    fn points_insert_in_order_and_stop_at_eight() {
        let mut c = CurvePoints::EMPTY;
        assert_eq!(c.insert([0.5, 0.5]), Some(0));
        assert_eq!(c.insert([0.2, 0.3]), Some(0));
        assert_eq!(c.insert([0.8, 0.9]), Some(2));
        assert_eq!(c.insert([0.5, 0.1]), None, "one point per input");
        assert_eq!(c.as_slice(), &[[0.2, 0.3], [0.5, 0.5], [0.8, 0.9]]);
        c.remove(1);
        let mut d = CurvePoints::EMPTY;
        d.insert([0.8, 0.9]);
        d.insert([0.2, 0.3]);
        assert_eq!(c, d, "a removed point leaves nothing behind");
        for i in 0..CURVE_POINTS {
            c.insert([0.05 + i as f32 * 0.01, 0.5]);
        }
        assert_eq!(c.len(), CURVE_POINTS);
        assert_eq!(c.insert([0.99, 0.5]), None, "the curve holds eight");
    }

    /// The sections hold `Adjustment::ALL` in order, each a contiguous run, so the
    /// card's folds, the file and the MCP list agree; `moved` counts a section's
    /// amounts away from rest.
    #[test]
    fn the_sections_split_the_list_in_order() {
        let regrouped: Vec<Adjustment> = AdjustSection::ALL
            .into_iter()
            .flat_map(AdjustSection::members)
            .collect();
        assert_eq!(regrouped, Adjustment::ALL, "sections out of ALL's order");
        assert_eq!(
            AdjustSection::Light.members().collect::<Vec<_>>(),
            [
                Adjustment::Exposure,
                Adjustment::Contrast,
                Adjustment::Highlights,
                Adjustment::Shadows,
                Adjustment::WhitePoint,
                Adjustment::Midpoint,
                Adjustment::BlackPoint,
            ]
        );
        assert_eq!(Adjustment::Fade.section(), AdjustSection::Looks);
        assert_eq!(Adjustment::Dim.section(), AdjustSection::Looks);
        assert_eq!(AdjustSection::Balance.members().count(), 0);
        let mut a = ImageAdjust {
            exposure: 0.18,
            shadows: 0.24,
            black_point: 0.14,
            fade: 0.3,
            ..ImageAdjust::NEUTRAL
        };
        a.set_balance(BalanceTone::Shadows, BalanceAxis::CyanRed, -0.12);
        a.set_balance(BalanceTone::Highlights, BalanceAxis::YellowBlue, 0.2);
        assert_eq!(AdjustSection::Light.moved(&a), 3);
        assert_eq!(AdjustSection::Colour.moved(&a), 0);
        assert_eq!(AdjustSection::Balance.moved(&a), 2);
        assert_eq!(AdjustSection::Looks.moved(&a), 1);
    }

    /// Midpoint is a gamma between the ends: it moves the middle and holds both
    /// ends, the midtone triangle sits where the tones come out half way, and an
    /// inner point is still drawn on the curve.
    ///
    /// flip: `curve_shown` without the gamma's inverse → fails at "round trip".
    #[test]
    fn the_midpoint_bends_the_middle_and_holds_the_ends() {
        let mut a = ImageAdjust {
            black_point: 0.1,
            white_point: 0.2,
            ..ImageAdjust::NEUTRAL
        };
        assert!(
            (a.midpoint_input() - 0.45).abs() < 1e-6,
            "at rest, half way"
        );
        a.midpoint = 0.5;
        assert!(a.curve_at(0.45) > 0.55, "brighter in the middle");
        assert_eq!(a.curve_at(0.1), 0.0, "black stays");
        assert_eq!(a.curve_at(0.8), 1.0, "white stays");
        let at = a.midpoint_input();
        assert!(
            (a.curve_at(at) - 0.5).abs() < 1e-4,
            "the triangle is half way"
        );
        assert!((a.midpoint_at(at) - 0.5).abs() < 1e-3, "and maps back");
        a.curve.insert(a.curve_stored([0.5, 0.7])).unwrap();
        let [x, y] = a.curve_shown(a.curve.as_slice()[0]);
        assert!(
            (x - 0.5).abs() < 1e-4 && (y - 0.7).abs() < 1e-4,
            "round trip"
        );
        assert!((a.curve_at(x) - y).abs() < 1e-3, "on the curve");
    }

    /// Dim pulls the white end's output down; its Out and fade's agree with the
    /// table.
    #[test]
    fn dim_is_the_white_ends_output() {
        let a = ImageAdjust {
            dim: 0.25,
            ..ImageAdjust::NEUTRAL
        };
        assert_eq!(a.curve_ends().1, [1.0, 0.75]);
        let table = a.tone_table().expect("dim is a table");
        assert!((table[TONE_STEPS - 1] - 0.75).abs() < 1e-6, "white is 75%");
        assert_eq!(table[0], 0.0, "black stays");
    }

    /// A channel's Levels place that channel's curve alone, after the master's:
    /// red's black point and dim move red's table and leave green and blue, a
    /// channel's out-of-range amount is refused, and the file carries them.
    ///
    /// flip: `channel_at` evaluating `curves[c]` bare, without `levels[c]` → fails
    /// at "red's black point clips".
    #[test]
    fn a_channels_levels_move_that_channel_alone() {
        let mut a = ImageAdjust::NEUTRAL;
        a.levels[0] = Levels {
            black_point: 0.25,
            dim: 0.2,
            ..Levels::NEUTRAL
        };
        assert!(!a.is_default(), "channel Levels are not the neutral value");
        let t = a.tone_tables().expect("red's Levels draw");
        assert_eq!(t[0][TONE_STEPS / 8], 0.0, "red's black point clips");
        assert!(
            (t[0][TONE_STEPS - 1] - 0.8).abs() < 1e-6,
            "red's white dims"
        );
        assert_eq!(t[1], t[2], "green and blue untouched");
        assert!(
            (t[1][TONE_STEPS - 1] - 1.0).abs() < 1e-6,
            "green's white stays"
        );
        // After the master: master fade lifts black before red's own ends see it.
        a.fade = 0.5;
        assert!(
            a.channel_at(0, 0.0) > 0.0,
            "the master's lift reaches red's curve"
        );

        let bad = ImageAdjust {
            levels: [
                Levels::NEUTRAL,
                Levels {
                    midpoint: 2.0,
                    ..Levels::NEUTRAL
                },
                Levels::NEUTRAL,
            ],
            ..ImageAdjust::NEUTRAL
        };
        assert!(bad.pipeline().is_none(), "green's midpoint 2 is refused");
        assert!(!bad.is_default(), "and is not written away");

        let json = serde_json::to_string(&a).unwrap();
        assert!(json.contains("\"levels\""), "{json}");
        let back: ImageAdjust = serde_json::from_str(&json).unwrap();
        assert_eq!(back, a, "the levels round-trip");
        let plain = serde_json::to_string(&ImageAdjust::NEUTRAL).unwrap();
        assert!(
            !plain.contains("levels"),
            "neutral Levels are not written: {plain}"
        );
        assert_ne!(
            a.key_bits(),
            ImageAdjust {
                levels: [Levels::NEUTRAL; 3],
                ..a
            }
            .key_bits(),
            "the cache key sees them"
        );
    }

    /// A channel's curve and its balance move that channel alone, and balance
    /// keeps the channel's table rising with every tone at full either way.
    ///
    /// flip: the midtones' 0.48 raised to 0.9 in `BalanceTone::weight` → fails at
    /// "never turns back".
    #[test]
    fn channels_move_alone_and_balance_stays_monotone() {
        let mut a = ImageAdjust::NEUTRAL;
        a.curves[2].insert([0.5, 0.7]).unwrap();
        let p = a.pipeline().expect("a blue curve draws");
        let t = p.curve.expect("tables");
        assert_eq!(t[0], t[1], "red and green untouched");
        assert!(t[2][16] > t[0][16] + 0.1, "blue lifted in the middle");
        let mid = p.apply([0.5, 0.5, 0.5]);
        assert!((mid[0] - 0.5).abs() < 1e-6 && mid[2] > 0.6, "{mid:?}");
        // Every sign of the three: the steepest fall is shadows and midtones
        // pulling opposite ways.
        for signs in 0..8 {
            let mut b = ImageAdjust::NEUTRAL;
            for (i, tone) in BalanceTone::ALL.into_iter().enumerate() {
                let sign = if signs >> i & 1 == 1 { 1.0 } else { -1.0 };
                b.set_balance(tone, BalanceAxis::CyanRed, sign);
            }
            let t = b.tone_tables().expect("balance draws");
            for w in t[0].windows(2) {
                assert!(w[1] >= w[0] - 1e-6, "never turns back: {:?}", t[0]);
            }
            assert_eq!(t[1], t[2], "green and blue untouched");
        }
        let mut c = ImageAdjust::NEUTRAL;
        c.set_balance(BalanceTone::Highlights, BalanceAxis::YellowBlue, 0.4);
        let t = c.tone_tables().unwrap();
        assert_eq!(t[2][0], 0.0, "highlights leave black alone");
        assert!(
            t[2][TONE_STEPS - 2] > t[0][TONE_STEPS - 2],
            "and lift blue's top"
        );
        c.balance[0][0] = 2.0;
        assert!(
            c.pipeline().is_none(),
            "an amount past its range is refused"
        );
    }

    /// Every amount's key is its field's name in the file.
    #[test]
    fn each_key_is_the_files_own() {
        for k in Adjustment::ALL {
            let mut a = ImageAdjust::NEUTRAL;
            k.set(&mut a, 0.5);
            let json = serde_json::to_string(&a).unwrap();
            assert_eq!(json, format!(r#"{{"{}":0.5}}"#, k.key()), "{}", k.label());
        }
    }

    /// A curve whose inputs sit closer than a slope can divide by is refused,
    /// and one rising by next to nothing between steep neighbours stays finite.
    /// flip: `CurvePoints::is_usable` asking only that inputs rise → fails at
    /// "refused"; `eval` without the overflow arm → fails at "finite".
    #[test]
    fn a_curve_the_arithmetic_cannot_hold_is_refused_or_stays_finite() {
        let read = |json: &str| serde_json::from_str::<ImageAdjust>(json).expect("reads");
        let tiny = read(r#"{"curve":[[1e-45,0.0],[3e-45,0.5]]}"#);
        assert!(tiny.pipeline().is_none(), "refused");
        let fine = read(r#"{"curve":[[0.01,0.0],[0.02,0.5]]}"#);
        assert!(fine.pipeline().is_some(), "a curve 0.01 apart draws");
        // The middle segment rises by a subnormal into a steep one.
        let odd = read(r#"{"curve":[[0.5,0.0],[0.6,1e-45]]}"#);
        assert!(odd.pipeline().is_some(), "fixture: drawn");
        for i in 0..=100 {
            let y = odd.curve.eval(i as f32 / 100.0);
            assert!(y.is_finite(), "finite at {i}: {y}");
        }
    }
}
