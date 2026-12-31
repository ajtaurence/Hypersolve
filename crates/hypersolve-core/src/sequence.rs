//! Pruning redundant move sequences.
//!
//! Many sequences give the same state: a move after one on the same cell merges with
//! it, some pairs on different cells commute, and there are other short relations.
//! A [`SequenceFilter`] allows a move only if every window of up to three moves
//! ending with it is the *canonical* sequence of its state: the first one found by a
//! breadth-first search that tries moves in list order (so shortest, then
//! lexicographically smallest).
//!
//! **No solution is lost.** Replacing a window that is not canonical by the canonical
//! sequence for its state gives an equal product that is shorter, or as long and
//! lexicographically smaller. Repeating this must stop, at a sequence that every
//! window passes. So every state reachable in `d` moves has an allowed sequence of
//! at most `d` moves: a search over allowed sequences finds every distance, though not
//! every sequence.
//!
//! Over all 92 moves this cuts the branching factor from 69 (no move on the previous
//! move's cell) to 61.9, and over the 44 moves of H1 from 33 to 22.4. At depth 3 it
//! leaves exactly one sequence per state.

use std::collections::HashSet;
use std::sync::LazyLock;

use crate::{Cube, Move};

/// The moves allowed after the last two moves, over a list of up to 128 moves.
/// Moves are named by their position in the list; masks have bit `i` for position `i`.
#[derive(Clone, Debug)]
pub struct SequenceFilter {
    n: usize,
    /// Indexed by `prev * (n + 1) + last`, with `n` for "no move".
    masks: Box<[u128]>,
}

/// The last two moves of a sequence, by position in the list: all that a [`SequenceFilter`]
/// goes by. Carrying it down a search avoids looking them up.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Recent(usize);

impl Recent {
    /// After one more move, by its position.
    #[inline(always)]
    pub fn then(self, m: usize) -> Recent {
        Recent((self.0 & 0xff) << 8 | m)
    }
}

/// The length of the windows checked.
const WINDOW: usize = 3;

impl SequenceFilter {
    /// The filter for sequences over all moves, in the order of their indices. Made once.
    pub fn all() -> &'static SequenceFilter {
        static ALL: LazyLock<SequenceFilter> =
            LazyLock::new(|| SequenceFilter::new(&Move::all().collect::<Vec<_>>()));
        &ALL
    }

    /// The filter for sequences over `moves`, which must be closed under inverses
    /// (any generator set is).
    pub fn new(moves: &[Move]) -> SequenceFilter {
        let n = moves.len();
        assert!(n <= 128, "at most 128 moves");
        // Breadth-first, in list order: the first sequence to reach a state is its canonical
        // one, and its windows are canonical too.
        let mut masks = vec![0u128; (n + 1) * (n + 1)];
        let mut seen = HashSet::from([Cube::SOLVED]);
        let mut frontier = vec![(Cube::SOLVED, n, n)];
        for length in 1..=WINDOW {
            let mut next = Vec::new();
            for (cube, prev, last) in frontier {
                let mask = &mut masks[prev * (n + 1) + last];
                for (i, &m) in moves.iter().enumerate() {
                    let x = cube.apply(m);
                    if seen.insert(x) {
                        *mask |= 1 << i;
                        if length < WINDOW {
                            next.push((x, last, i));
                        }
                    }
                }
            }
            frontier = next;
        }
        SequenceFilter {
            n,
            masks: masks.into_boxed_slice(),
        }
    }

    /// The number of moves in the list.
    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// The start of a sequence.
    #[inline(always)]
    pub fn start(&self) -> Recent {
        Recent(self.n << 8 | self.n)
    }

    /// The moves allowed after `recent`.
    #[inline(always)]
    pub fn mask(&self, recent: Recent) -> u128 {
        self.masks[(recent.0 >> 8) * (self.n + 1) + (recent.0 & 0xff)]
    }

    /// The moves allowed after `path`, for the filter over all moves.
    #[inline(always)]
    pub fn after(&self, path: &[Move]) -> u128 {
        let last = &path[path.len().saturating_sub(WINDOW - 1)..];
        let recent = last.iter().fold(self.start(), |r, m| r.then(m.index()));
        self.mask(recent)
    }

    /// Whether the whole sequence of positions is allowed.
    pub fn allows(&self, seq: &[usize]) -> bool {
        let mut recent = self.start();
        seq.iter().all(|&m| {
            let allowed = self.mask(recent) >> m & 1 == 1;
            recent = recent.then(m);
            allowed
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(f: &SequenceFilter, moves: &[Move], depth: usize) -> (usize, HashSet<Cube>) {
        let mut count = 0;
        let mut states = HashSet::new();
        let mut stack = vec![(Cube::SOLVED, f.start(), 0)];
        while let Some((c, recent, d)) = stack.pop() {
            if d == depth {
                count += 1;
                states.insert(c);
                continue;
            }
            let mask = f.mask(recent);
            for (i, &m) in moves.iter().enumerate() {
                if mask >> i & 1 == 1 {
                    stack.push((c.apply(m), recent.then(i), d + 1));
                }
            }
        }
        (count, states)
    }

    #[test]
    fn one_sequence_per_state_up_to_three_moves() {
        let moves: Vec<Move> = Move::all().collect();
        let f = SequenceFilter::new(&moves);
        // The sphere sizes of the 92-move Cayley graph.
        for (d, sphere) in [(1, 92), (2, 6150), (3, 381_216)] {
            let (count, states) = allowed(&f, &moves, d);
            assert_eq!((count, states.len()), (sphere, sphere), "depth {d}");
        }
    }

    #[test]
    fn no_move_follows_one_on_the_same_cell() {
        let moves: Vec<Move> = Move::all().collect();
        let f = SequenceFilter::new(&moves);
        for a in 0..92 {
            for b in 0..92 {
                if a / 23 == b / 23 {
                    assert!(!f.allows(&[a, b]));
                }
            }
        }
    }
}
