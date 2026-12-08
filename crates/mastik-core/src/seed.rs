//! Fixed, machine-independent seeding: the splitmix64 finaliser, FNV-1a, a
//! splitmix64 stream, and the actors derived parts are minted under.

use crate::NodeId;
use std::collections::HashSet;

/// The splitmix64 finaliser.
pub(crate) fn splitmix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// FNV-1a over a string, for seeding from names and ids.
pub(crate) fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// The actor `id`'s derived parts are minted under, `salt` naming the kind of
/// part: the same node and salt always give the same actor, never 0.
pub(crate) fn derived_actor(id: NodeId, salt: u64) -> u64 {
    // splitmix64's finaliser: fixed, so the same chart always draws the same ids.
    let z = splitmix((id.actor ^ id.seq.rotate_left(32)) ^ salt);
    // Actor 0 is the one a migration writes item ids under.
    z.max(1)
}

/// A splitmix64 stream: small, seedable and the same on every machine. Shared
/// with `distort`'s Roughen, whose preview must be what Apply bakes.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(parts: &[u64]) -> Self {
        Rng(parts.iter().fold(0x9E37_79B9_7F4A_7C15, |h, p| {
            splitmix(h ^ p.wrapping_add(0x9E37_79B9))
        }))
    }

    /// A number in `0..1`.
    pub(crate) fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        splitmix(self.0)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    pub(crate) fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi.saturating_sub(lo) + 1)
    }

    pub(crate) fn pick<'a>(&mut self, xs: &'a [String]) -> &'a str {
        match xs.len() {
            0 => "",
            n => &xs[self.below(n as u64) as usize],
        }
    }

    pub(crate) fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }

    /// An entry of `xs` that `taken` does not hold, while one is left: the
    /// drawn one, or the next free one after it. Always one draw, so the
    /// stream stays in step whatever is taken.
    pub(crate) fn pick_fresh<'a>(&mut self, xs: &'a [String], taken: &HashSet<String>) -> &'a str {
        let n = xs.len();
        if n == 0 {
            return "";
        }
        let start = self.below(n as u64) as usize;
        (0..n)
            .map(|k| xs[(start + k) % n].as_str())
            .find(|x| !taken.contains(*x))
            .unwrap_or(&xs[start])
    }
}
