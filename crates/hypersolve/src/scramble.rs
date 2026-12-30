//! Verifiable random-state scrambles.
//!
//! A scramble starts from a *seed*: 16 random bytes, or any public random value such
//! as a randomness beacon's output. The seed is hashed to pick the target state, and
//! the scramble is a fast-solver solution that reaches it. Anyone can check a
//! scramble against its seed with [`verify`], without tables. Because the state comes
//! from a hash, nobody can choose a state and then find a seed for it: publishing the
//! seed commits to the state.
//!
//! Only the state is checked, not the moves (the fast solver isn't deterministic,
//! and any sequence reaching the state is as good).
//!
//! The derivation, [`target`], is part of the format: changing it invalidates every
//! published seed, and the fixtures in `tests/fixtures/scrambles.txt` pin it. It is
//! `index = u128::from_le_bytes(sha256(DOMAIN ‖ seed)[..16]) mod N_STATES`, then
//! [`Cube::from_index`]. The modulus skews the distribution by under 10⁻⁸.
//!
//! To reach the target `X`, the solver solves `X⁻¹`: a solution `s` has `X⁻¹·s = 1`,
//! so `s = X` and applying `s` to the solved state gives `X`. No sequence is inverted.

use std::fmt;
use std::str::FromStr;

use hypersolve_core::index::N_STATES;
use hypersolve_core::{Cube, Move};
use sha2::{Digest, Sha256};

use crate::fast::{FastOptions, FastSolver};

/// Prepended to the seed before hashing, so the hash is used for nothing else.
pub const DOMAIN: &[u8] = b"hypersolve scramble v1\0";

/// Bytes in a seed from [`random`].
pub const SEED_BYTES: usize = 16;

/// The bytes a scramble's state is derived from, written in lowercase hex.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Seed(pub Box<[u8]>);

impl fmt::Display for Seed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// A seed that isn't hex, or is empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseSeedError;

impl fmt::Display for ParseSeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a seed is a non-empty, even number of hex digits")
    }
}

impl std::error::Error for ParseSeedError {}

impl FromStr for Seed {
    type Err = ParseSeedError;

    fn from_str(s: &str) -> Result<Seed, ParseSeedError> {
        let s = s.trim();
        if s.is_empty() || !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ParseSeedError);
        }
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| ParseSeedError))
            .collect::<Result<_, _>>()
            .map(Seed)
    }
}

/// A move sequence and the seed of the state it reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scramble {
    pub seed: Seed,
    pub moves: Vec<Move>,
}

impl Scramble {
    /// The state the moves reach from solved ([`target`] of the seed, if genuine).
    pub fn state(&self) -> Cube {
        Cube::SOLVED.apply_all(self.moves.iter().copied())
    }
}

/// The state a seed stands for.
pub fn target(seed: &[u8]) -> Cube {
    let hash = Sha256::new()
        .chain_update(DOMAIN)
        .chain_update(seed)
        .finalize();
    let index = u128::from_le_bytes(hash[..16].try_into().unwrap()) % N_STATES;
    Cube::from_index(index).unwrap()
}

/// A scramble from a fresh seed of [`SEED_BYTES`] bytes drawn from `rng` (use a
/// cryptographic one, such as `rand::rng()`, so seeds can't be predicted). The search
/// uses `options`: a short time limit is plenty, since any solution works and a
/// shorter one is just nicer to apply. `None` if it found no solution in its limits.
pub fn random<R: rand::Rng + ?Sized>(
    solver: &FastSolver,
    rng: &mut R,
    options: &FastOptions,
) -> Option<Scramble> {
    let mut seed = [0; SEED_BYTES];
    rng.fill(&mut seed);
    from_seed(solver, Seed(seed.into()), options)
}

/// A scramble for `seed`. `None` if the search found no solution within its limits.
pub fn from_seed(solver: &FastSolver, seed: Seed, options: &FastOptions) -> Option<Scramble> {
    let moves = solver.solve(&target(&seed.0).inverse(), options).solution?;
    Some(Scramble { seed, moves })
}

/// Whether `moves` reach the state `seed` stands for.
pub fn verify(seed: &[u8], moves: &[Move]) -> bool {
    Cube::SOLVED.apply_all(moves.iter().copied()) == target(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_round_trip_through_hex() {
        let s: Seed = "00ff10Ab".parse().unwrap();
        assert_eq!(&*s.0, &[0x00, 0xff, 0x10, 0xab]);
        assert_eq!(s.to_string(), "00ff10ab");
        for bad in ["", "abc", "zz", "+a", "é0"] {
            assert_eq!(bad.parse::<Seed>(), Err(ParseSeedError), "{bad:?}");
        }
    }

    #[test]
    fn verify_checks_the_state_reached() {
        let seed = b"any bytes at all";
        let x = target(seed);
        assert_ne!(x, target(b"any bytes at alm"));
        // Moves that reach `x`, found the slow way: none of the first moves do.
        assert!(!verify(seed, &[]));
        assert!(Move::all().all(|m| !verify(seed, &[m])));
        // The fixtures (tests/scramble.rs) check genuine scrambles.
    }
}
