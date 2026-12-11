//! Invariant 8's guards and clamps: the limits on the numbers the model stores,
//! which `apply`, `InsertSubtree` and the loader all run.

use kurbo::Affine;

/// Whether `opacity` is in the range nodes accept (§5.7, `BadOpacity`).
pub fn valid_opacity(opacity: f32) -> bool {
    (0.0..=1.0).contains(&opacity)
}

/// Whether every coefficient of a transform is finite (`OpError::NonFinite`).
///
/// Asked by the operation that writes the field and by the loader. [`crate::build::local_for_world`]
/// can produce the value this refuses (a singular parent inverts to `NaN`) but
/// cannot report an error, so the guard lives here.
pub fn affine_is_finite(t: Affine) -> bool {
    t.as_coeffs().iter().all(|c| c.is_finite())
}

/// Whether every channel of a stored colour is finite (`OpError::NonFinite`):
/// a `NaN` channel saves as `null` and the file does not reopen.
pub fn color_is_finite(c: peniko::Color) -> bool {
    c.components.iter().all(|f| f.is_finite())
}

/// The largest magnitude a stored length or coordinate may have: a node's size,
/// a path's points, a transform's coefficients, a pivot.
///
/// A million document units is far past any design, while a number with no
/// ceiling stalls every pass that walks a shape's extent. It bounds each stored
/// number, not their products: a scale on a large shape can still reach a size
/// the GPU cannot draw, which the scene walk skips (`scene::MAX_DEVICE_EXTENT`).
/// The operations and the loader clamp to it rather than refuse, so a gesture
/// past it commits at it; the app's numeric fields stop at it too.
pub const GEOMETRY_LIMIT: f64 = 1_000_000.0;

/// `v` held to ±[`GEOMETRY_LIMIT`]. A `NaN` passes through, so callers test
/// finiteness first.
pub fn clamp_coord(v: f64) -> f64 {
    v.clamp(-GEOMETRY_LIMIT, GEOMETRY_LIMIT)
}

/// `t` with every coefficient held to ±[`GEOMETRY_LIMIT`]: the translation one
/// by one, and the linear part scaled as a whole until its largest coefficient
/// is at the limit, so a rotation, skew or mirror keeps its shape.
pub fn clamp_affine(t: Affine) -> Affine {
    let [a, b, c, d, e, f] = t.as_coeffs();
    let largest = a.abs().max(b.abs()).max(c.abs()).max(d.abs());
    let k = if largest > GEOMETRY_LIMIT {
        GEOMETRY_LIMIT / largest
    } else {
        1.0
    };
    // Each product held too: `x * (L / x)` can round an ulp past `L`, and a
    // second clamp would then shift every coefficient.
    let s = |v: f64| clamp_coord(v * k);
    Affine::new([s(a), s(b), s(c), s(d), clamp_coord(e), clamp_coord(f)])
}

/// Whether `t` can be inverted without manufacturing a value the file cannot
/// hold.
///
/// A singular matrix has finite coefficients but inverts to all `NaN`, which
/// `serde_json` writes as `null` and the next load rejects. Threshold-free on
/// purpose (no epsilon to tune). Not a model validator: a singular transform is
/// legal to store; this is the guard a reader asks before inverting.
pub fn affine_is_invertible(t: Affine) -> bool {
    affine_is_finite(t) && affine_is_finite(t.inverse())
}
