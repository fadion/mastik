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

#[cfg(test)]
mod tests {
    use super::*;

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
