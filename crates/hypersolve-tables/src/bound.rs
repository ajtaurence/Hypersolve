//! Lower bounds on distance to solved, the common interface of all heuristics.
//!
//! A bound is *admissible for a move set* when it never exceeds the true distance
//! using those moves. Tables built over a restricted move set (phase tables) are
//! admissible only for searches that use that same restricted set; heuristics for
//! optimal search over all 92 moves must be built with all 92.

use hypersolve_core::{Cube, Move};

use crate::coord::Coordinate;
use crate::filter::{FuseFilter, hash128};
use crate::table::{DepthTable, Encoding};

/// A lower bound on the distance from a state to solved.
pub trait LowerBound: Sync {
    fn lower_bound(&self, c: &Cube) -> u8;
}

impl<B: LowerBound + ?Sized> LowerBound for &B {
    #[inline]
    fn lower_bound(&self, c: &Cube) -> u8 {
        (**self).lower_bound(c)
    }
}

impl<B: LowerBound + ?Sized> LowerBound for Box<B> {
    #[inline]
    fn lower_bound(&self, c: &Cube) -> u8 {
        (**self).lower_bound(c)
    }
}

/// The exact distance of a state's coordinate in a distance table: the distance in the
/// projected puzzle, a lower bound in the full one.
#[derive(Debug)]
pub struct TableBound<C> {
    pub coord: C,
    pub table: DepthTable,
    /// The moves the table was built with (needed to decode [`Encoding::Mod3`]).
    pub moves: Vec<Move>,
}

impl<C: Coordinate> LowerBound for TableBound<C> {
    #[inline]
    fn lower_bound(&self, c: &Cube) -> u8 {
        let i = self.coord.rank(c);
        let v = self.table.get(i);
        if self.table.encoding() == Encoding::Nibble && v != Encoding::Nibble.unreached() {
            return v;
        }
        // Mod3 needs a descent (slow; use Nibble tables or incremental decoding in
        // searches). An unreached entry is beyond the table's radius.
        self.table
            .exact_depth(&self.coord, &self.moves, i)
            .unwrap_or(self.table.radius() + 1)
    }
}

/// The largest of several bounds.
#[derive(Debug)]
pub struct Max<B>(pub Vec<B>);

impl<B: LowerBound> LowerBound for Max<B> {
    #[inline]
    fn lower_bound(&self, c: &Cube) -> u8 {
        self.0.iter().map(|b| b.lower_bound(c)).max().unwrap_or(0)
    }
}

/// A key function for ball filters: equal on states with equal distance to solved,
/// such as a symmetry-canonical form's hash.
pub type StateKey = fn(&Cube) -> u64;

/// The key of a state's class under frames and inversion (distance is constant on
/// these classes): the hash of [`Cube::representative`], about 0.2 µs.
pub fn canonical_key(c: &Cube) -> u64 {
    hash128(c.representative().to_u128())
}

/// A filter over (the keys of) every state within `radius` of solved. A miss proves
/// the distance is more than `radius`.
#[derive(Debug)]
pub struct BallBound {
    pub filter: FuseFilter,
    pub radius: u8,
    pub key: StateKey,
}

impl LowerBound for BallBound {
    #[inline]
    fn lower_bound(&self, c: &Cube) -> u8 {
        if self.filter.contains((self.key)(c)) {
            0
        } else {
            self.radius + 1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::coord::{C3Orientation, IoSeparation, stabilizing_moves};
    use crate::filter::Width;
    use crate::table::{BuildOptions, build};

    /// Canonical classes at distance exactly 0..=radius.
    fn ball_classes(radius: usize) -> Vec<HashSet<Cube>> {
        let mut shells = vec![HashSet::from([Cube::SOLVED.representative()])];
        for d in 1..=radius {
            let mut next = HashSet::new();
            // Classes include inverses, and the neighbours of X⁻¹ are not those of X.
            for c in shells[d - 1].iter().flat_map(|c| [*c, c.inverse()]) {
                for m in Move::all() {
                    let k = c.apply(m).representative();
                    if !shells.iter().any(|s| s.contains(&k)) {
                        next.insert(k);
                    }
                }
            }
            shells.push(next);
        }
        shells
    }

    #[test]
    fn ball_filter_bound_is_sound() {
        let shells = ball_classes(3);
        assert_eq!(
            shells.iter().map(HashSet::len).collect::<Vec<_>>(),
            [1, 4, 39, 850]
        );
        let ball: HashSet<Cube> = shells[..3].iter().flatten().copied().collect();
        let keys = ball.iter().map(|c| hash128(c.to_u128())).collect();
        let bound = BallBound {
            filter: FuseFilter::build(keys, Width::W8),
            radius: 2,
            key: canonical_key,
        };
        // Every state within the ball has bound 0; depth-3 states mostly get 3, and any
        // that do not are false positives of the filter.
        for c in &ball {
            assert_eq!(bound.lower_bound(c), 0);
        }
        let misses = shells[3]
            .iter()
            .filter(|c| bound.lower_bound(c) == 3)
            .count();
        assert!(
            misses >= shells[3].len() * 95 / 100,
            "{misses} of {}",
            shells[3].len()
        );
    }

    #[test]
    fn table_bounds_agree_across_encodings_and_max_combines() {
        let moves: Vec<Move> = stabilizing_moves(&crate::coord::K4Orientation);
        let nib = TableBound {
            coord: C3Orientation,
            table: build(
                &C3Orientation,
                &moves,
                Encoding::Nibble,
                BuildOptions::default(),
            ),
            moves: moves.clone(),
        };
        let mod3 = TableBound {
            coord: C3Orientation,
            table: build(
                &C3Orientation,
                &moves,
                Encoding::Mod3,
                BuildOptions::default(),
            ),
            moves: moves.clone(),
        };
        let all: Vec<Move> = Move::all().collect();
        let io = TableBound {
            coord: IoSeparation,
            table: build(
                &IoSeparation,
                &all,
                Encoding::Nibble,
                BuildOptions::default(),
            ),
            moves: all,
        };
        let mut c = Cube::SOLVED;
        for (n, &m) in moves.iter().cycle().step_by(7).take(40).enumerate() {
            c = c.apply(m);
            let a = nib.lower_bound(&c);
            assert_eq!(a, mod3.lower_bound(&c));
            assert!(usize::from(a) <= n + 1);
            let both: Max<&dyn LowerBound> = Max(vec![&nib, &io]);
            assert_eq!(both.lower_bound(&c), a.max(io.lower_bound(&c)));
        }
    }
}
