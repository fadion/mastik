//! Small spellings shared by every surface that writes a number for people:
//! the editor, the agents' reads, the scripts and the exports.

use serde_json::Value;

/// `n` as a joined string, the bar and the command log show it: a whole number
/// bare, else at most three decimals with the trailing zeros trimmed, and never
/// `-0`. From 1e15 up there are no decimals to trim, and the rounding would
/// overflow near `f64::MAX`, so such a number is written whole.
pub fn number(n: f64) -> String {
    if !n.is_finite() || n.abs() >= 1e15 {
        return n.to_string();
    }
    let s = fixed(n, 3);
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `n` at exactly `places` decimals, zeros kept, a half rounded away from zero
/// and never `-0`: *8.20*. A half is one of the number as a person writes it, so
/// `1.005` at 2 places is *1.01* though the double nearest it lies a hair under;
/// a sum or product that lands a hair off a half is read as that half too.
pub fn fixed(n: f64, places: u8) -> String {
    let places = usize::from(places);
    // From 1e15 up there are no decimals to round.
    if !n.is_finite() || n.abs() >= 1e15 {
        return match n.is_finite() {
            true => format!("{n:.places$}"),
            false => n.to_string(),
        };
    }
    // Fifteen significant digits, what a double always holds, are the number
    // without its rounding; where they stop short of the place asked for, the
    // shortest text that reads back as `n`.
    let whole = format!("{:.0}", n.abs().trunc());
    let kept = 15usize.saturating_sub(whole.len());
    let text = match kept > places {
        true => format!("{:.kept$}", n.abs()),
        false => n.abs().to_string(),
    };
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let up = frac.as_bytes().get(places).is_some_and(|d| *d >= b'5');
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(places)).collect();
    digits.resize(int.len() + places, b'0');
    if up {
        let nines = digits.iter().rev().take_while(|d| **d == b'9').count();
        let turned = digits.len() - nines;
        digits[turned..].fill(b'0');
        match turned.checked_sub(1) {
            Some(i) => digits[i] += 1,
            None => digits.insert(0, b'1'),
        }
    }
    let mut out = String::with_capacity(digits.len() + 2);
    if n < 0.0 && digits.iter().any(|d| *d != b'0') {
        out.push('-');
    }
    let point = digits.len() - places;
    for (i, d) in digits.into_iter().enumerate() {
        if i == point {
            out.push('.');
        }
        out.push(char::from(d));
    }
    out
}

/// A count with thousands marked by commas, *2,184*.
pub fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `n` and its noun, with an `s` past one: *1 layer*, *3 layers*.
pub fn count(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

/// `n` and its noun, for a noun whose plural is not an added `s`: *1 match*,
/// *2 matches*.
pub fn count_as(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `s` with its first letter capitalised, the rest kept: a word or a reason
/// opening a sentence, in sentence case.
pub fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// When [`hex`] writes a colour's alpha byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HexAlpha {
    /// `#rrggbb`: the alpha is written elsewhere, or the colour is opaque.
    Never,
    /// `#rrggbbaa` whatever the alpha.
    Always,
    /// `#rrggbbaa` only when the colour is not opaque.
    WhenTranslucent,
}

/// A colour as `#` and lowercase hex bytes, each rounded to the nearest; the
/// caller names when the alpha is written. A surface that shows capitals or no
/// `#` reshapes this one spelling.
pub fn hex(c: peniko::Color, alpha: HexAlpha) -> String {
    let [r, g, b, a] = c.to_rgba8().to_u8_array();
    match (alpha, a) {
        (HexAlpha::Always, _) | (HexAlpha::WhenTranslucent, 0..=254) => {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
        _ => format!("#{r:02x}{g:02x}{b:02x}"),
    }
}

/// Hex digits, without their `#`, read as a colour's bytes: `rgb`, `rgba`,
/// `rrggbb` or `rrggbbaa`, the alpha `None` when the digits give none. A short
/// digit is doubled, so `F` is `FF` and `FFF` is white. `None` for any other
/// length or a non-hex digit; the caller owns the prefix and the trimming.
pub fn parse_hex(digits: &str) -> Option<([u8; 3], Option<u8>)> {
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let short = |i: usize| u8::from_str_radix(&digits[i..=i], 16).ok().map(|n| n * 17);
    let long = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some(match digits.len() {
        3 => ([short(0)?, short(1)?, short(2)?], None),
        4 => ([short(0)?, short(1)?, short(2)?], Some(short(3)?)),
        6 => ([long(0)?, long(2)?, long(4)?], None),
        8 => ([long(0)?, long(2)?, long(4)?], Some(long(6)?)),
        _ => return None,
    })
}

/// A colour's components as `#rrggbb`, or `#rrggbbaa` when not opaque, each
/// rounded to the nearest byte: at most half of a 1/255 step, which no eye sees,
/// for a colour a quarter of the size of its components. `None` for one outside
/// sRGB's 0–1, which a byte cannot hold.
pub(crate) fn nearest_hex(components: &[Value]) -> Option<String> {
    let [r, g, b, a] = components else {
        return None;
    };
    let mut bytes = [0u8; 4];
    for (byte, c) in bytes.iter_mut().zip([r, g, b, a]) {
        let f = c.as_f64()?;
        if !(0.0..=1.0).contains(&f) {
            return None;
        }
        *byte = (f * 255.0).round() as u8;
    }
    let [r, g, b, a] = bytes;
    Some(match a {
        255 => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
    })
}

/// A colour as [`nearest_hex`] writes it, `None` outside sRGB's 0–1.
pub(crate) fn nearest_hex_of(c: peniko::Color) -> Option<String> {
    let components: Vec<Value> = c
        .components
        .iter()
        .map(|&f| Value::from(f64::from(f)))
        .collect();
    nearest_hex(&components)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each alpha policy, and a written colour reads back as itself.
    #[test]
    fn a_colour_writes_its_alpha_as_asked() {
        let half = peniko::Color::from_rgba8(0x12, 0xab, 0xff, 0x80);
        let solid = peniko::Color::from_rgba8(0x12, 0xab, 0xff, 0xff);
        assert_eq!(hex(half, HexAlpha::Never), "#12abff");
        assert_eq!(hex(solid, HexAlpha::Always), "#12abffff");
        assert_eq!(hex(half, HexAlpha::WhenTranslucent), "#12abff80");
        assert_eq!(hex(solid, HexAlpha::WhenTranslucent), "#12abff");
        assert_eq!(
            parse_hex(&hex(half, HexAlpha::Always)[1..]),
            Some(([0x12, 0xab, 0xff], Some(0x80)))
        );
    }

    /// The four lengths, the doubled short digit, and the refusals.
    #[test]
    fn hex_digits_read_as_bytes() {
        assert_eq!(parse_hex("fff"), Some(([255, 255, 255], None)));
        assert_eq!(parse_hex("1234"), Some(([0x11, 0x22, 0x33], Some(0x44))));
        assert_eq!(parse_hex("0A0b0C"), Some(([10, 11, 12], None)));
        assert_eq!(parse_hex("00000080"), Some(([0, 0, 0], Some(0x80))));
        assert_eq!(parse_hex("12345"), None);
        assert_eq!(parse_hex("ggg"), None);
        assert_eq!(parse_hex("é0"), None);
        assert_eq!(parse_hex(""), None);
    }

    #[test]
    fn a_number_reads_at_three_places_trimmed_and_never_minus_zero() {
        assert_eq!(number(2.0), "2");
        assert_eq!(number(0.125), "0.125");
        assert_eq!(number(1.50049), "1.5");
        assert_eq!(number(-0.0001), "0");
    }

    /// Zeros stay, a half rounds away from zero, and no size overflows.
    #[test]
    fn a_fixed_number_keeps_its_zeros_and_is_never_minus_zero() {
        assert_eq!(fixed(8.2, 2), "8.20");
        assert_eq!(fixed(0.1 + 0.2, 2), "0.30");
        assert_eq!(fixed(2.5, 0), "3");
        assert_eq!(fixed(-2.5, 0), "-3");
        assert_eq!(fixed(-0.001, 2), "0.00", "never minus zero");
        assert!(fixed(f64::MAX, 10).starts_with("17976"), "no overflow");
    }

    /// A half is the written number's, not its double's, which may lie under it;
    /// one a sum or product lands on counts too, and a nine carries.
    /// flip: `fixed` rounding `n * 10^places` → fails at the first.
    #[test]
    fn a_fixed_number_rounds_as_it_is_written() {
        for (n, places, want) in [
            (1.005, 2, "1.01"),
            (8.325, 2, "8.33"),
            (1.255, 2, "1.26"),
            (10.235, 2, "10.24"),
            (-1.005, 2, "-1.01"),
            (1.1 * 1.15, 2, "1.27"),
            (1.004, 2, "1.00"),
            (0.0045, 2, "0.00"),
            (9.995, 2, "10.00"),
            (99.5, 0, "100"),
            (0.1, 10, "0.1000000000"),
            (123456789012345.5, 1, "123456789012345.5"),
            (0.05, 0, "0"),
        ] {
            assert_eq!(fixed(n, places), want, "{n} at {places}");
        }
        assert_eq!(number(1.0005), "1.001");
    }

    #[test]
    fn a_count_is_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(2184), "2,184");
        assert_eq!(grouped(1_000_000), "1,000,000");
    }
}
