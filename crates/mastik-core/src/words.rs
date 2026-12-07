//! Small spellings shared by every surface that writes a number for people:
//! the editor, the agents' reads, the scripts and the exports.

/// `n` as a joined string, the bar and the command log show it: a whole number
/// bare, else at most three decimals with the trailing zeros trimmed, and never
/// `-0`. From 1e15 up there are no decimals to trim, and the rounding would
/// overflow near `f64::MAX`, so such a number is written whole.
pub fn number(n: f64) -> String {
    if !n.is_finite() || n.abs() >= 1e15 {
        return n.to_string();
    }
    let r = (n * 1000.0).round() / 1000.0;
    let s = format!("{r:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_owned() }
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_count_is_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(2184), "2,184");
        assert_eq!(grouped(1_000_000), "1,000,000");
    }
}
