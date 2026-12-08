//! 4×5 colour matrices over straight-alpha sRGB, row-major, each row
//! `[r g b a offset]` — `feColorMatrix type="matrix"`'s layout, so an SVG writer
//! emits one unchanged. A picture's adjustments (`image::ImageAdjust`) and a
//! layer's filters (`mastik_render::effects::filter_matrix`) build from these.

/// The matrix that changes nothing.
pub const IDENTITY: [f32; 20] = [
    1.0, 0.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, 0.0,
];

/// SVG's own luminance coefficients, not Rec.601's: the ones `feColorMatrix`'s
/// `saturate` and `hueRotate` are written with.
pub const LUMINANCE: [f32; 3] = [0.213, 0.715, 0.072];

/// A matrix that scales each colour channel and touches nothing else.
pub fn diagonal(r: f32, g: f32, b: f32) -> [f32; 20] {
    let mut m = [0.0f32; 20];
    for (i, k) in [r, g, b, 1.0].into_iter().enumerate() {
        m[i * 5 + i] = k;
    }
    m
}

/// `feColorMatrix type="saturate"` at `k`: `0` is grey, `1` the identity.
pub fn saturate(k: f32) -> [f32; 20] {
    let mut m = IDENTITY;
    for row in 0..3 {
        for (col, l) in LUMINANCE.into_iter().enumerate() {
            let own = if row == col { 1.0 } else { 0.0 };
            m[row * 5 + col] = l + k * (own - l);
        }
    }
    m
}

/// `feColorMatrix type="hueRotate"` by `turn` radians, to the spec's
/// coefficients; no turn is the identity exactly.
pub fn hue_rotate(turn: f32) -> [f32; 20] {
    if turn == 0.0 {
        return IDENTITY;
    }
    let (sin, cos) = turn.sin_cos();
    let [lr, lg, lb] = LUMINANCE;
    let mut m = IDENTITY;
    let rows = [
        [
            lr + cos * (1.0 - lr) - sin * lr,
            lg - cos * lg - sin * lg,
            lb - cos * lb + sin * (1.0 - lb),
        ],
        [
            lr - cos * lr + sin * 0.143,
            lg + cos * (1.0 - lg) + sin * 0.140,
            lb - cos * lb - sin * 0.283,
        ],
        [
            lr - cos * lr - sin * (1.0 - lr),
            lg - cos * lg + sin * lg,
            lb + cos * (1.0 - lb) + sin * lb,
        ],
    ];
    for (row, coeffs) in rows.into_iter().enumerate() {
        m[row * 5..row * 5 + 3].copy_from_slice(&coeffs);
    }
    m
}

/// `after` applied to the result of `before` — one matrix doing the work of
/// two, with the fifth column carried through as the offset it is.
pub fn compose(after: &[f32; 20], before: &[f32; 20]) -> [f32; 20] {
    let mut out = [0.0f32; 20];
    for row in 0..4 {
        for col in 0..4 {
            out[row * 5 + col] = (0..4)
                .map(|k| after[row * 5 + k] * before[k * 5 + col])
                .sum();
        }
        out[row * 5 + 4] = (0..4)
            .map(|k| after[row * 5 + k] * before[k * 5 + 4])
            .sum::<f32>()
            + after[row * 5 + 4];
    }
    out
}
