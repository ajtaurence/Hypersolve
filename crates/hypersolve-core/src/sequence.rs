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

use std::collections::HashMap;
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
        // Breadth-first, in list order: the first sequence to reach a state is its
        // canonical one.
        let mut canonical: HashMap<Cube, Vec<u8>> = HashMap::new();
        canonical.insert(Cube::SOLVED, Vec::new());
        let mut frontier = vec![(Cube::SOLVED, Vec::new())];
        for _ in 0..WINDOW {
            let mut next = Vec::new();
            for (c, seq) in &frontier {
                for (i, &m) in moves.iter().enumerate() {
                    let x = c.apply(m);
                    if let std::collections::hash_map::Entry::Vacant(e) = canonical.entry(x) {
                        let mut s: Vec<u8> = seq.clone();
                        s.push(i as u8);
                        e.insert(s.clone());
                        next.push((x, s));
                    }
                }
            }
            frontier = next;
        }
        let is_canonical = |seq: &[u8]| {
            let x = seq
                .iter()
                .fold(Cube::SOLVED, |c, &i| c.apply(moves[usize::from(i)]));
            canonical.get(&x).is_some_and(|s| s.as_slice() == seq)
        };
        let ok2: Vec<Vec<bool>> = (0..n as u8)
            .map(|a| (0..n as u8).map(|b| is_canonical(&[a, b])).collect())
            .collect();
        let none = n;
        let mut masks = vec![0u128; (n + 1) * (n + 1)];
        let all = if n == 128 {
            u128::MAX
        } else {
            (1u128 << n) - 1
        };
        masks[none * (n + 1) + none] = all;
        for a in 0..n {
            masks[none * (n + 1) + a] = (0..n).filter(|&b| ok2[a][b]).fold(0, |m, b| m | 1 << b);
            for b in 0..n {
                if !ok2[a][b] {
                    continue;
                }
                masks[a * (n + 1) + b] = (0..n)
                    .filter(|&c| ok2[b][c] && is_canonical(&[a as u8, b as u8, c as u8]))
                    .fold(0, |m, c| m | 1 << c);
            }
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

    /// The position meaning "no move", for [`SequenceFilter::after`].
    pub fn none(&self) -> usize {
        self.n
    }

    /// The moves allowed after `prev` then `last` (positions, or
    /// [`SequenceFilter::none`] at the start of a sequence).
    #[inline(always)]
    pub fn after(&self, prev: usize, last: usize) -> u128 {
        self.masks[prev * (self.n + 1) + last]
    }

    /// The moves allowed after `path`, for the filter over all moves.
    #[inline(always)]
    pub fn after_path(&self, path: &[Move]) -> u128 {
        let at = |back: usize| {
            path.len()
                .checked_sub(back)
                .map_or(self.n, |i| path[i].index())
        };
        self.after(at(2), at(1))
    }

    /// The filter's state at the start of a sequence. States stand for the last two
    /// moves; carrying one down a search avoids looking them up.
    #[inline(always)]
    pub fn start(&self) -> usize {
        self.n << 8 | self.n
    }

    /// The moves allowed in `state`.
    #[inline(always)]
    pub fn mask(&self, state: usize) -> u128 {
        self.after(state >> 8, state & 0xff)
    }

    /// The state after move `m` (a position) in `state`. (States pack the last two
    /// positions in two bytes, so this needs no division.)
    #[inline(always)]
    pub fn next(&self, state: usize, m: usize) -> usize {
        (state & 0xff) << 8 | m
    }

    /// Whether the whole sequence of positions is allowed.
    pub fn allows(&self, seq: &[usize]) -> bool {
        let (mut prev, mut last) = (self.n, self.n);
        for &m in seq {
            if self.after(prev, last) >> m & 1 == 0 {
                return false;
            }
            (prev, last) = (last, m);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn allowed(f: &SequenceFilter, moves: &[Move], depth: usize) -> (usize, HashSet<Cube>) {
        let mut count = 0;
        let mut states = HashSet::new();
        let mut stack = vec![(Cube::SOLVED, f.none(), f.none(), 0)];
        while let Some((c, prev, last, d)) = stack.pop() {
            if d == depth {
                count += 1;
                states.insert(c);
                continue;
            }
            let mask = f.after(prev, last);
            for (i, &m) in moves.iter().enumerate() {
                if mask >> i & 1 == 1 {
                    stack.push((c.apply(m), last, i, d + 1));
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
