//! Coordinates: maps from states onto `0..size` that are compatible with moves.
//!
//! A coordinate is *well defined* under a move set when the coordinate of a child
//! depends only on the coordinate of the parent and the move. Then a breadth-first
//! search over coordinate values gives exact distances in the projected puzzle, which
//! are admissible lower bounds for the full puzzle under the same moves.

use hypersolve_core::kernels::Kernel;
use hypersolve_core::{A4, Cube, Move, Symmetry};

/// A projection of the state space.
pub trait Coordinate: Sync {
    /// A short, stable identifier (used in table file names and headers).
    fn name(&self) -> &str;

    /// Number of coordinate values.
    fn size(&self) -> u64;

    /// The coordinate of a state.
    fn rank(&self, c: &Cube) -> u64;

    /// Some state with coordinate `i`.
    fn unrank(&self, i: u64) -> Cube;
}

/// The coordinate reached from coordinate `i` by move `m`.
#[inline]
pub fn apply<C: Coordinate + ?Sized, K: Kernel>(coord: &C, k: K, i: u64, m: Move) -> u64 {
    coord.rank(&k.apply(&coord.unrank(i), m))
}

/// Checks on random states that `coord` is well defined under `moves`, and that
/// `rank(unrank(i)) == i`. Panics with a description on failure.
pub fn check_well_defined<C: Coordinate + ?Sized>(coord: &C, moves: &[Move], samples: usize) {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        // splitmix64
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let random_index =
        |r: u64, r2: u64| (u128::from(r) << 64 | u128::from(r2)) % hypersolve_core::N_STATES;
    for _ in 0..samples {
        let c = Cube::from_index(random_index(next(), next())).unwrap();
        let i = coord.rank(&c);
        assert!(i < coord.size(), "{}: rank {i} out of range", coord.name());
        let rep = coord.unrank(i);
        rep.validate().expect("representative is a valid state");
        assert_eq!(
            coord.rank(&rep),
            i,
            "{}: rank(unrank({i})) differs",
            coord.name()
        );
        for &m in moves {
            assert_eq!(
                coord.rank(&c.apply(m)),
                coord.rank(&rep.apply(m)),
                "{}: not well defined under {m:?}",
                coord.name()
            );
        }
    }
}

/// Checks well-definedness and the unrank round trip on given states, for coordinates
/// defined only on a subgroup (pass states of that subgroup and its moves).
pub fn check_well_defined_on<C: Coordinate + ?Sized>(coord: &C, moves: &[Move], states: &[Cube]) {
    for c in states {
        let i = coord.rank(c);
        assert!(i < coord.size(), "{}: rank {i} out of range", coord.name());
        let rep = coord.unrank(i);
        assert_eq!(
            coord.rank(&rep),
            i,
            "{}: rank(unrank({i})) differs",
            coord.name()
        );
        for &m in moves {
            assert_eq!(
                coord.rank(&c.apply(m)),
                coord.rank(&rep.apply(m)),
                "{}: not well defined under {m:?}",
                coord.name()
            );
        }
    }
}

/// Splitmix-sampled random states (deterministic).
fn sample_states(samples: usize) -> impl Iterator<Item = Cube> {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    (0..samples).map(move |_| {
        let i = (u128::from(next()) << 64 | u128::from(next())) % hypersolve_core::N_STATES;
        Cube::from_index(i).unwrap()
    })
}

/// The frames that act on `coord`: those `S` for which the coordinate of a conjugated
/// state depends only on the coordinate of the state, checked on random states and
/// their representatives. Only these may be used to symmetry-reduce a table over
/// `coord`; a frame preserving the solved set need not act on the coordinate.
pub fn acting_symmetries<C: Coordinate + ?Sized>(coord: &C, samples: usize) -> Vec<Symmetry> {
    let states: Vec<(Cube, Cube)> = sample_states(samples)
        .map(|c| (c, coord.unrank(coord.rank(&c))))
        .collect();
    Symmetry::all()
        .filter(|&s| {
            states
                .iter()
                .all(|(c, rep)| coord.rank(&c.conjugate(s).0) == coord.rank(&rep.conjugate(s).0))
        })
        .collect()
}

/// The two state halves as little-endian words (positions 0..7 and 8..15).
#[inline]
pub(crate) fn halves(c: &Cube) -> (u64, u64) {
    let x = c.to_u128();
    (x as u64, (x >> 64) as u64)
}

/// Gathers bits `shift..shift+2` of each byte of `x` into a 16-bit number (byte `i`
/// to bits `2i`).
#[inline]
pub(crate) fn gather2(x: u64, shift: u32) -> u64 {
    let mut t = (x >> shift) & 0x0303_0303_0303_0303;
    t = (t | t >> 6) & 0x000f_000f_000f_000f;
    t = (t | t >> 12) & 0x0000_00ff_0000_00ff;
    (t | t >> 24) & 0xffff
}

/// Gathers bit `shift` of each byte of `x` into an 8-bit number (byte `i` to bit `i`).
#[inline]
pub(crate) fn gather1(x: u64, shift: u32) -> u64 {
    let mut t = (x >> shift) & 0x0101_0101_0101_0101;
    t = (t | t >> 7) & 0x0003_0003_0003_0003;
    t = (t | t >> 14) & 0x0000_000f_0000_000f;
    (t | t >> 28) & 0xff
}

/// The moves whose state has the same coordinate as solved: for a coordinate whose
/// solved set is a subgroup, these generate (a subgroup of) it.
pub fn stabilizing_moves<C: Coordinate + ?Sized>(coord: &C) -> Vec<Move> {
    let solved = coord.rank(&Cube::SOLVED);
    Move::all()
        .filter(|m| coord.rank(m.cube()) == solved)
        .collect()
}

/// Whether `moves` is closed under inverses (required for distance tables).
pub fn is_symmetric(moves: &[Move]) -> bool {
    moves.iter().all(|m| moves.contains(&m.inverse()))
}

/// The K4 part of every orientation: `4^15 = 2^30` values. Its solved set is the
/// subgroup H1 (generated by 44 of the 92 moves); distance to H1 is phase 1 of a
/// reduction solver.
#[derive(Copy, Clone, Debug, Default)]
pub struct K4Orientation;

impl Coordinate for K4Orientation {
    fn name(&self) -> &str {
        "k4"
    }

    fn size(&self) -> u64 {
        1 << 30
    }

    /// Bits 4–5 of bytes 0..15 as a 30-bit number (two bits per position).
    #[inline]
    fn rank(&self, c: &Cube) -> u64 {
        let (lo, hi) = halves(c);
        gather2(lo, 4) | (gather2(hi, 4) & 0x3fff) << 16
    }

    #[inline]
    fn unrank(&self, i: u64) -> Cube {
        let mut bytes = [0u8; 16];
        for (p, byte) in bytes.iter_mut().enumerate() {
            *byte = p as u8 | (((i >> (2 * p)) & 3) as u8) << 4;
        }
        bytes[15] = 15;
        Cube::from_bytes(bytes).expect("K4 orientations are unconstrained")
    }
}

impl K4Orientation {
    /// [`Coordinate::rank`], using the kernel's `pext` when it is a fast instruction.
    #[inline]
    pub fn rank_with<K: Kernel>(&self, k: K, c: &Cube) -> u64 {
        if !K::HAS_PEXT {
            return self.rank(c);
        }
        let (lo, hi) = halves(c);
        k.pext(lo, 0x3030_3030_3030_3030) | k.pext(hi, 0x0030_3030_3030_3030) << 16
    }
}

/// The C3 part of every orientation: `3^14` values (the last is fixed by the others).
#[derive(Copy, Clone, Debug, Default)]
pub struct C3Orientation;

impl Coordinate for C3Orientation {
    fn name(&self) -> &str {
        "c3"
    }

    fn size(&self) -> u64 {
        3u64.pow(14)
    }

    #[inline]
    fn rank(&self, c: &Cube) -> u64 {
        let b = c.bytes();
        let mut r = 0u64;
        for p in (0..14).rev() {
            r = r * 3 + u64::from(b[p] >> 6);
        }
        r
    }

    fn unrank(&self, mut i: u64) -> Cube {
        let mut pieces = [0u8; 16];
        let mut ori = [A4::IDENTITY; 16];
        let mut sum = 0;
        for p in 0..15 {
            pieces[p] = p as u8;
            let c = if p < 14 {
                let c = (i % 3) as u8;
                i /= 3;
                c
            } else {
                (3 - sum % 3) % 3
            };
            sum += c;
            ori[p] = A4::from_parts(0, c);
        }
        pieces[15] = 15;
        Cube::from_parts(pieces, ori).expect("valid C3 representative")
    }
}

/// Which of positions 0..15 hold the seven O-cell pieces (homes 8..15):
/// `C(15, 7) = 6435` values.
#[derive(Copy, Clone, Debug, Default)]
pub struct IoSeparation;

const fn binomial(n: u64, k: u64) -> u64 {
    if k > n {
        return 0;
    }
    let mut r = 1;
    let mut i = 0;
    while i < k {
        r = r * (n - i) / (i + 1);
        i += 1;
    }
    r
}

/// `IO_CHUNK[j][before][m]`: the combinatorial-number-system terms of the O positions
/// in chunk `j` (positions `5j..5j+5`, set bits of `m`), given `before` O positions
/// in earlier chunks.
static IO_CHUNK: [[[u16; 32]; 8]; 3] = {
    let mut t = [[[0u16; 32]; 8]; 3];
    let mut j = 0;
    while j < 3 {
        let mut before = 0;
        while before < 8 {
            let mut m = 0;
            while m < 32 {
                let (mut r, mut k, mut p) = (0u64, before as u64, 0);
                while p < 5 {
                    if m >> p & 1 == 1 {
                        k += 1;
                        r += binomial(5 * j as u64 + p as u64, k);
                    }
                    p += 1;
                }
                t[j][before][m] = r as u16;
                m += 1;
            }
            before += 1;
        }
        j += 1;
    }
    t
};

impl IoSeparation {
    /// Bit `p` set when position `p` holds an O piece (home 8..15).
    #[inline]
    pub fn mask(c: &Cube) -> usize {
        let (lo, hi) = halves(c);
        (gather1(lo, 3) | (gather1(hi, 3) & 0x7f) << 8) as usize
    }

    /// The rank of a [`IoSeparation::mask`], from three 5-position chunks (an
    /// L1-resident table instead of a 64 KB one).
    #[inline]
    pub fn rank_mask(mask: usize) -> u64 {
        let (m0, m1, m2) = (mask & 31, mask >> 5 & 31, mask >> 10 & 31);
        let n0 = m0.count_ones() as usize;
        let n1 = n0 + m1.count_ones() as usize;
        u64::from(IO_CHUNK[0][0][m0] + IO_CHUNK[1][n0][m1] + IO_CHUNK[2][n1.min(7)][m2])
    }
}

impl Coordinate for IoSeparation {
    fn name(&self) -> &str {
        "io"
    }

    fn size(&self) -> u64 {
        binomial(15, 7)
    }

    /// Combinatorial number system over the positions of O pieces.
    #[inline]
    fn rank(&self, c: &Cube) -> u64 {
        IoSeparation::rank_mask(IoSeparation::mask(c))
    }

    fn unrank(&self, mut i: u64) -> Cube {
        let mut is_o = [false; 15];
        for k in (1..=7u64).rev() {
            let mut p = k - 1;
            while binomial(p + 1, k) <= i {
                p += 1;
            }
            i -= binomial(p, k);
            is_o[p as usize] = true;
        }
        let mut pieces = [15u8; 16];
        let (mut next_i, mut next_o) = (0u8, 8u8);
        for p in 0..15 {
            if is_o[p] {
                pieces[p] = next_o;
                next_o += 1;
            } else {
                pieces[p] = next_i;
                next_i += 1;
            }
        }
        let ori = [A4::IDENTITY; 16];
        match Cube::from_parts(pieces, ori) {
            Ok(c) => c,
            Err(_) => {
                // Odd permutation: swap two I pieces, which keeps the coordinate.
                let a = pieces.iter().position(|&x| x == 0).unwrap();
                let b = pieces.iter().position(|&x| x == 1).unwrap();
                pieces.swap(a, b);
                Cube::from_parts(pieces, ori).unwrap()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_are_well_defined_under_all_moves() {
        let all: Vec<Move> = Move::all().collect();
        check_well_defined(&K4Orientation, &all, 200);
        check_well_defined(&C3Orientation, &all, 200);
        check_well_defined(&IoSeparation, &all, 200);
    }

    #[test]
    fn unrank_round_trips() {
        for coord in [
            &K4Orientation as &dyn Coordinate,
            &C3Orientation,
            &IoSeparation,
        ] {
            let n = coord.size();
            for i in (0..n).step_by((n / 5000).max(1) as usize).chain([n - 1]) {
                assert_eq!(coord.rank(&coord.unrank(i)), i, "{}", coord.name());
            }
        }
    }

    #[test]
    fn symmetry_actions() {
        let counts: Vec<usize> = [
            &K4Orientation as &dyn Coordinate,
            &C3Orientation,
            &IoSeparation,
        ]
        .iter()
        .map(|c| acting_symmetries(*c, 64).len())
        .collect();
        // Pinned: per-position coordinates are acted on by few frames, because
        // renormalization moves piece homes. Sym-reducing them needs other coordinates.
        assert_eq!(counts, [6, 8, 6]);
        assert!(acting_symmetries(&K4Orientation, 8).contains(&Symmetry::new(0).unwrap()));
    }

    #[test]
    fn fast_ranks_match_reference_loops() {
        for i in 0..2000u64 {
            let c = Cube::from_index(
                u128::from(i).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835)
                    % hypersolve_core::N_STATES,
            )
            .unwrap();
            let b = c.bytes();
            let k4 = (0..15)
                .rev()
                .fold(0u64, |r, p| r << 2 | u64::from(b[p] >> 4 & 3));
            assert_eq!(K4Orientation.rank(&c), k4);
            assert_eq!(
                K4Orientation.rank_with(hypersolve_core::kernels::Scalar, &c),
                k4
            );
            #[cfg(target_arch = "x86_64")]
            if let Some(a) = hypersolve_core::kernels::Avx512::detect() {
                assert_eq!(K4Orientation.rank_with(a, &c), k4);
            }
            let mask = (0..15).fold(0usize, |m, p| m | usize::from(b[p] >> 3 & 1) << p);
            assert_eq!(IoSeparation::mask(&c), mask);
        }
    }

    #[test]
    fn h1_has_44_generators() {
        let h1 = stabilizing_moves(&K4Orientation);
        assert_eq!(h1.len(), 44);
        assert!(is_symmetric(&h1));
    }
}
