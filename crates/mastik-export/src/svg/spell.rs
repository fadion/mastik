//! How the file spells its numbers, path data and text: the pass's decimal
//! places, and the formatters every attribute is written through.

use super::*;

thread_local! {
    /// The decimal places [`fmt`] writes, set for one pass by [`svg_framed`]. A
    /// thread-local because `fmt` is the spelling of every number in the file,
    /// reached from far too many places to hand a parameter to.
    static PRECISION: std::cell::Cell<u8> =
        const { std::cell::Cell::new(mastik_core::export::MAX_PRECISION) };
}

/// Puts [`PRECISION`] back when the pass ends, a panic included.
pub(super) struct PrecisionScope(u8);

impl PrecisionScope {
    pub(super) fn set(places: u8) -> Self {
        Self(PRECISION.with(|p| p.replace(places.min(mastik_core::export::MAX_PRECISION))))
    }
}

impl Drop for PrecisionScope {
    fn drop(&mut self) {
        PRECISION.with(|p| p.set(self.0));
    }
}

/// A `d` attribute, rounded like every other number (`BezPath::to_svg` prints
/// full `f64` precision). The JSON snapshot's path is this string too: full
/// precision carried the platform's math library into the 16th digit.
pub(crate) fn path_d(path: &mastik_core::kurbo::BezPath) -> String {
    use mastik_core::kurbo::PathEl;
    let p = |pt: mastik_core::kurbo::Point| format!("{},{}", fmt(pt.x), fmt(pt.y));
    let mut out = String::new();
    for el in path.elements() {
        if !out.is_empty() {
            out.push(' ');
        }
        match el {
            PathEl::MoveTo(a) => out.push_str(&format!("M{}", p(*a))),
            PathEl::LineTo(a) => out.push_str(&format!("L{}", p(*a))),
            PathEl::QuadTo(a, b) => out.push_str(&format!("Q{} {}", p(*a), p(*b))),
            PathEl::CurveTo(a, b, c) => {
                out.push_str(&format!("C{} {} {}", p(*a), p(*b), p(*c)));
            }
            PathEl::ClosePath => out.push('Z'),
        }
    }
    out
}

/// Format a float compactly: integers without a decimal point, else trimmed.
/// Shared with the code export, whose CSS numbers want the same spelling.
pub(crate) fn fmt(v: f64) -> String {
    // A non-finite number is written as `0`: `NaN`/`inf` is no SVG `<number>` and
    // would make the whole file unparseable. A floor; producers are guarded at their
    // own ends (e.g. [`effect_region`]).
    if !v.is_finite() {
        return "0".to_string();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    fmt_places(v, PRECISION.with(|p| p.get()) as usize)
}

/// [`fmt`] at [`MAX_PRECISION`](mastik_core::export::MAX_PRECISION) whatever the
/// spec's precision: for unitless numbers (opacities, stop offsets, colour
/// matrices, a miter limit, a text path's offset, a keyed scale or trim), where a
/// rounding error scales with what they multiply.
pub(crate) fn fmt_unit(v: f64) -> String {
    fmt_fixed(v, mastik_core::export::MAX_PRECISION as usize)
}

/// Significant digits [`fmt_matrix`] keeps of a matrix's largest scale term.
pub(super) const MATRIX_DIGITS: i32 = 7;

/// An affine's six coefficients as [`fmt_unit`] writes them, but with at least
/// [`MATRIX_DIGITS`] significant digits of its largest scale term: a large
/// picture's pattern scale is a small number multiplying thousands of pixels,
/// and four places leave its far edge a visible fraction of a unit short.
pub(crate) fn fmt_matrix(a: Affine) -> [String; 6] {
    let coeffs = a.as_coeffs();
    let scale = coeffs[..4].iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let floor = mastik_core::export::MAX_PRECISION as i32;
    let places = match scale.is_finite() && scale > 0.0 {
        // Capped so a degenerate scale cannot ask for hundreds of places.
        true => (MATRIX_DIGITS - 1 - scale.log10().floor() as i32).clamp(floor, 17),
        false => floor,
    };
    coeffs.map(|v| fmt_fixed(v, places as usize))
}

/// `v` at `places` decimals, whole numbers bare and a non-finite number `0`.
pub(super) fn fmt_fixed(v: f64, places: usize) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    fmt_places(v, places)
}

/// `v` at `places` decimals, trailing zeros trimmed only after a decimal point:
/// at 0 places there is none, and trimming would eat the integer's own zeros.
pub(crate) fn fmt_places(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    // `-0` is dust (a rounded rect's box top is `-8.88e-16`), never worth writing.
    match s {
        "-0" => "0".to_string(),
        s => s.to_string(),
    }
}

/// `s` as XML text or attribute content. A char outside XML 1.0's `Char`
/// production (C0 controls but tab, LF and CR; U+FFFE/U+FFFF) is dropped: one
/// would make the whole file unparseable, and credit text and names come from
/// the network and from imports.
pub(crate) fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(ch),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod fmt_tests {
    use super::*;

    /// At no places a number rounds to its whole number with its zeros kept, and
    /// a fraction under one half is `0`, never empty.
    /// flip: `fmt_places` trimming without a decimal point → fails at `19.7`.
    #[test]
    fn no_places_keeps_whole_numbers_whole() {
        let _places = PrecisionScope::set(0);
        assert_eq!(fmt(19.7), "20");
        assert_eq!(fmt(100.3), "100");
        assert_eq!(fmt(0.4), "0");
        assert_eq!(fmt(-0.4), "0");
        assert_eq!(fmt(9.6), "10");
        assert_eq!(fmt_unit(0.4), "0.4");
    }

    /// At two places the trim still stops at the point.
    #[test]
    fn two_places_trims_trailing_zeros() {
        let _places = PrecisionScope::set(2);
        assert_eq!(fmt(25.333_333), "25.33");
        assert_eq!(fmt(10.004), "10");
        assert_eq!(fmt(0.5), "0.5");
        assert_eq!(fmt_unit(0.222_222), "0.2222");
    }
}
