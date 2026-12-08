//! The app's id policy: the actor every `IdSource` it makes mints under.

/// A per-process-random actor id (§5.2, invariant 3).
///
/// Core has no RNG policy, so the app supplies one: `RandomState` is OS-seeded
/// per process and the clock breaks ties, enough for two sessions never to pick
/// the same actor, which keeps ids from colliding across files and peers. An
/// import's worker mints from one of its own, the session's `IdSource` being the
/// frame's.
pub(crate) fn random_actor() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0),
    );
    // Never 0: a zero actor reads like "unset" in the wire form.
    h.finish() | 1
}
