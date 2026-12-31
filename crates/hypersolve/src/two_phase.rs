//! The fast solver's second search, for shorter solutions than the three phases find in
//! the same time: every path of exactly `a` moves to H1, for `a` from 4 up, then one
//! lookup in [`H1Ball`] to see whether the state it reaches is within `b` moves of
//! solved. Paths that differ only in how they twist the last cell share a lookup.
//!
//! About one state of H1 in 4·10⁷ is within 8 moves. There are some 10⁸ paths of 9 moves
//! over the 8 distinct images, so a search through them finds a solution of 17 for more
//! than half of all states.
//!
//! Paths are listed depth first with the distance to H1 as a bound. The last three moves
//! come from a list for each K4 coordinate ([`PhaseOne`]), so nearly all the time goes to
//! the paths' ends: one move application, one hash and one lookup for each group.

use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};

use hypersolve_core::kernels::{self, Kernel};
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Move, N_MOVES, SignedPerm};
use hypersolve_tables::coord::{Coordinate, K4Orientation};
use hypersolve_tables::h1_ball::{H1Ball, RADIUS};
use hypersolve_tables::subgroup::h1_moves;
use hypersolve_tables::table::{DepthTable, Mod3View};

use crate::fast::{Shared, distinct_images};

/// Moves at the end of phase 1 that come from a list.
const TAIL: usize = 3;
/// Distinct images: more only repeat the same paths (the K4 coordinate has four views,
/// with and without inversion).
const IMAGES: usize = 8;
/// What to search, in order: moves in phase 1, and moves of H1 to add to the ends. With
/// `n` added, `a` moves cover solutions of `a + n + 8` whose second part is out of the
/// table's reach, and for a small `a` that takes few lookups.
pub(crate) const ROUNDS: [(usize, usize); 19] = [
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (5, 3),
    (6, 2),
    (7, 1),
    (5, 4),
    (6, 3),
    (7, 2),
    (8, 1),
    (9, 0),
    (7, 3),
    (8, 2),
    (9, 1),
    (10, 0),
    (11, 0),
    (12, 0),
];
/// The most moves of H1 a round adds.
const MAX_EXTRA: usize = 4;
/// Rounds that leave fewer moves than this to phase 2 are skipped: they would find next
/// to nothing for their size.
const MIN_BUDGET: usize = 5;

/// Coordinates to positions in a list: open addressing, at most half full.
#[derive(Debug)]
struct Index {
    slots: Box<[(u32, u32)]>,
    shift: u32,
}

const EMPTY: u32 = u32::MAX;

impl Index {
    fn new(keys: impl ExactSizeIterator<Item = u32>) -> Index {
        let bits = (keys.len() * 2).next_power_of_two().trailing_zeros();
        let mut index = Index {
            slots: vec![(EMPTY, 0); 1 << bits].into(),
            shift: 32 - bits,
        };
        for (i, key) in keys.enumerate() {
            let mut h = index.home(key);
            while index.slots[h].0 != EMPTY {
                h = (h + 1) & (index.slots.len() - 1);
            }
            index.slots[h] = (key, i as u32);
        }
        index
    }

    #[inline(always)]
    fn home(&self, key: u32) -> usize {
        (key.wrapping_mul(0x9e37_79b1) >> self.shift) as usize
    }

    #[inline(always)]
    fn get(&self, key: u32) -> Option<usize> {
        let mut h = self.home(key);
        loop {
            let (k, i) = self.slots[h];
            if k == key {
                return Some(i as usize);
            }
            if k == EMPTY {
                return None;
            }
            h = (h + 1) & (self.slots.len() - 1);
        }
    }
}

/// The coordinates one step on, for all moves; padded to whole vectors.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
struct Row([u32; 96]);

/// Bits of a K4 coordinate that pick a [`Row`].
const DIGIT: u32 = 6;
const DIGITS: usize = 5;
/// Bits of the hash for [`PhaseOne::near`].
const NEAR_BITS: u32 = 23;

/// Tails whose states differ by a twist of one cell, which one probe of
/// [`H1Ball::cell_within`] answers for.
#[derive(Debug)]
struct Group {
    /// The state of one of them.
    state: Cube,
    axis: u8,
    /// Whether they all start with the same two moves.
    alike: bool,
    /// Their range in [`PhaseOne::tails`].
    from: u32,
    to: u32,
}

/// Tables for listing phase-1 paths, all small; made when the solver is.
#[derive(Debug)]
pub(crate) struct PhaseOne {
    filter: &'static SequenceFilter,
    all: Box<[Move]>,
    /// The moves of H1, by index, and the moves on each axis.
    h1: u128,
    axes: [u128; 4],
    /// Sequences of three moves into H1 whose last move isn't in H1, with their states,
    /// in the order of their groups.
    tails: Box<[([u8; TAIL], Cube)]>,
    /// The groups, by the coordinate they start from; a range for each in `tail_index`.
    groups: Box<[Group]>,
    tail_index: Index,
    group_ranges: Box<[(u32, u32)]>,
    /// The coordinates within 4 moves of H1, and the moves from each to one with tails.
    within4: Index,
    down: Box<[u128]>,
    /// A bit for each hash of a coordinate within 4: small enough to stay in cache, and
    /// nearly every probe is a rejection.
    near: Box<[u32]>,
    /// The coordinate after a move is linear in the coordinate (K4 is a vector space),
    /// up to a constant: the XOR of one row for each [`DIGIT`] bits of it.
    rows: Box<[Row]>,
    simd: bool,
}

#[inline(always)]
fn near_hash(rank: u32) -> u32 {
    rank.wrapping_mul(0x9e37_79b1) >> (32 - NEAR_BITS)
}

impl PhaseOne {
    pub(crate) fn new() -> PhaseOne {
        let all: Vec<Move> = Move::all().collect();
        let filter = SequenceFilter::all();
        let h1 = h1_moves().iter().fold(0u128, |a, m| a | 1 << m.index());
        let rank = |c: &Cube| K4Orientation.rank(c) as u32;

        let bits = |mask: u128| (0..N_MOVES).filter(move |i| mask >> i & 1 == 1);
        // The moves of H1 on each axis: the twists that a group ignores.
        let twists: [Vec<Move>; 4] = std::array::from_fn(|axis| {
            h1_moves()
                .into_iter()
                .filter(|m| m.axis() == axis)
                .collect()
        });
        let mut tails = Vec::new();
        for a in 0..N_MOVES {
            let after_a = filter.next(filter.start(), a);
            for b in bits(filter.mask(after_a)) {
                for c in bits(filter.mask(filter.next(after_a, b)) & !h1) {
                    let state = all[a].cube().apply(all[b]).apply(all[c]);
                    let from = rank(&state.inverse());
                    let axis = all[c].axis();
                    let least = twists[axis].iter().map(|&m| state.apply(m).to_u128());
                    let group = least.fold(state.to_u128(), u128::min);
                    tails.push((
                        (from, axis as u8, group),
                        [a as u8, b as u8, c as u8],
                        state,
                    ));
                }
            }
        }
        tails.sort_by_key(|t| (t.0, t.1));
        let mut groups = Vec::new();
        let (mut starts, mut ranges) = (Vec::<u32>::new(), Vec::<(u32, u32)>::new());
        let mut from = 0;
        for group in tails.chunk_by(|a, b| a.0 == b.0) {
            let ((start, axis, _), [a, b, _], state) = group[0];
            if starts.last() != Some(&start) {
                starts.push(start);
                ranges.push((groups.len() as u32, groups.len() as u32));
            }
            let to = from + group.len() as u32;
            groups.push(Group {
                state,
                axis,
                alike: group.iter().all(|t| t.1[..2] == [a, b]),
                from,
                to,
            });
            ranges.last_mut().expect("just added").1 += 1;
            from = to;
        }
        let tail_index = Index::new(starts.iter().copied());

        // The K4 coordinate has 2 bits for each of 15 positions.
        let after = |r: u32, m: Move| rank(&K4Orientation.unrank(u64::from(r)).apply(m));
        let mut rows = vec![Row([0; 96]); DIGITS << DIGIT];
        for (i, row) in rows.iter_mut().enumerate() {
            let (digit, value) = (i as u32 >> DIGIT, i as u32 & ((1 << DIGIT) - 1));
            for (to, &m) in row.0.iter_mut().zip(&all) {
                let constant = if digit == 0 { 0 } else { after(0, m) };
                *to = after(value << (DIGIT * digit), m) ^ constant;
            }
        }

        let mut t = PhaseOne {
            filter,
            h1,
            axes: std::array::from_fn(|axis| {
                let on = all.iter().filter(|m| m.axis() == axis);
                on.fold(0, |a, m| a | 1 << m.index())
            }),
            tails: tails.into_iter().map(|t| (t.1, t.2)).collect(),
            groups: groups.into(),
            tail_index,
            group_ranges: ranges.into(),
            within4: Index::new([0].into_iter()),
            down: Box::default(),
            near: vec![0; 1 << (NEAR_BITS - 5)].into(),
            rows: rows.into(),
            simd: kernels::level() == kernels::Level::Avx512,
            all: all.into(),
        };
        let mut seen = std::collections::HashSet::from([0u32]);
        let mut near = vec![0u32];
        let mut from = 0;
        for _ in 0..4 {
            let to = near.len();
            for i in from..to {
                let row = t.step(near[i]);
                near.extend(row.0[..N_MOVES].iter().filter(|&&r| seen.insert(r)));
            }
            from = to;
        }
        t.within4 = Index::new(near.iter().copied());
        // Every start of a tail is within 3, so what is a move before it is within 4.
        let mut down = vec![0; near.len()];
        for &start in &starts {
            let before = t.step(start);
            for m in Move::all() {
                let i = t.within4.get(before.0[m.inverse().index()]);
                down[i.expect("within 4") as usize] |= 1 << m.index();
            }
        }
        t.down = down.into();
        for &r in &near {
            t.near[(near_hash(r) >> 5) as usize] |= 1 << (near_hash(r) & 31);
        }
        t
    }

    /// Whether the sequence filter lets a tail follow a path that ends in state `f`.
    #[inline(always)]
    fn allows(&self, f: usize, tail: u32) -> bool {
        let [a, b, _] = self.tails[tail as usize].0.map(usize::from);
        self.filter.mask(f) >> a & 1 == 1 && self.filter.mask(self.filter.next(f, a)) >> b & 1 == 1
    }

    /// The coordinates after every move.
    #[inline(always)]
    fn step(&self, rank: u32) -> Row {
        let mut out = Row([0; 96]);
        for digit in 0..DIGITS {
            let value = rank >> (DIGIT * digit as u32) & ((1 << DIGIT) - 1);
            let row = &self.rows[digit << DIGIT | value as usize];
            for (o, x) in out.0.iter_mut().zip(&row.0) {
                *o ^= x;
            }
        }
        out
    }

    #[inline(always)]
    fn maybe_within4(&self, rank: u32) -> bool {
        let h = near_hash(rank);
        self.near[(h >> 5) as usize] >> (h & 31) & 1 == 1
    }

    /// The moves (by index) after which the coordinate `out` may be within 4.
    #[inline(always)]
    fn near_moves(&self, out: &Row) -> u128 {
        #[cfg(target_arch = "x86_64")]
        if self.simd {
            // SAFETY: the CPU has AVX-512, and hashes index `near` in bounds.
            return unsafe { x86::near_moves(&self.near, out) };
        }
        (0..N_MOVES)
            .filter(|&i| self.maybe_within4(out.0[i]))
            .fold(0, |a, i| a | 1 << i)
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{NEAR_BITS, Row};
    use hypersolve_core::N_MOVES;
    use std::arch::x86_64::*;

    /// Lanes of vector `i` that hold moves.
    fn live(i: usize) -> u16 {
        (0xffffu32 >> (16 * (i + 1)).saturating_sub(N_MOVES)) as u16
    }

    /// # Safety
    /// The CPU must support AVX-512F, and `near` must have a bit for every hash.
    #[target_feature(enable = "avx512f")]
    pub(super) unsafe fn near_moves(near: &[u32], ranks: &Row) -> u128 {
        assert!(near.len() == 1 << (NEAR_BITS - 5));
        let mut ok = 0u128;
        for i in 0..6 {
            // SAFETY: the row has 96 entries, aligned; hashes are below 2^NEAR_BITS.
            unsafe {
                let x = _mm512_load_si512(ranks.0.as_ptr().add(16 * i).cast());
                let h = _mm512_srli_epi32::<{ 32 - NEAR_BITS }>(_mm512_mullo_epi32(
                    x,
                    _mm512_set1_epi32(0x9e37_79b1_u32 as i32),
                ));
                let words = _mm512_mask_i32gather_epi32::<4>(
                    _mm512_setzero_si512(),
                    live(i),
                    _mm512_srli_epi32::<5>(h),
                    near.as_ptr().cast(),
                );
                let bit = _mm512_sllv_epi32(
                    _mm512_set1_epi32(1),
                    _mm512_and_si512(h, _mm512_set1_epi32(31)),
                );
                let found = _mm512_mask_test_epi32_mask(live(i), words, bit);
                ok |= u128::from(found) << (16 * i);
            }
        }
        ok
    }

    /// The moves whose coordinate has a value of `K4` mod 3 other than `value` (or
    /// equal to it, if `equal`).
    ///
    /// # Safety
    /// The CPU must support AVX-512F, and `words` must have 2 bits for every rank.
    #[target_feature(enable = "avx512f")]
    pub(super) unsafe fn mod3_moves(words: &[u64], ranks: &Row, value: u8, equal: bool) -> u128 {
        assert!(words.len() * 32 >= 1 << 30);
        let mut ok = 0u128;
        for i in 0..6 {
            // SAFETY: the row has 96 entries, aligned; ranks are below 2^30.
            unsafe {
                let x = _mm512_load_si512(ranks.0.as_ptr().add(16 * i).cast());
                let w = _mm512_mask_i32gather_epi32::<4>(
                    _mm512_setzero_si512(),
                    live(i),
                    _mm512_srli_epi32::<4>(x),
                    words.as_ptr().cast(),
                );
                let at = _mm512_slli_epi32::<1>(_mm512_and_si512(x, _mm512_set1_epi32(15)));
                let v = _mm512_and_si512(_mm512_srlv_epi32(w, at), _mm512_set1_epi32(3));
                let same = _mm512_cmpeq_epi32_mask(v, _mm512_set1_epi32(i32::from(value)));
                let found = if equal { same } else { !same } & live(i);
                ok |= u128::from(found) << (16 * i);
            }
        }
        ok
    }
}

/// An image of the state to solve.
struct Root {
    state: Cube,
    frame: SignedPerm,
    inverse: bool,
    /// Moves to H1.
    distance: u8,
}

/// The search of one state, shared by its workers.
pub(crate) struct TwoPhase<'a> {
    tables: &'a PhaseOne,
    k4: Mod3View<'a>,
    ball: &'a H1Ball,
    shared: &'a Shared<'a>,
    original: Cube,
    roots: Vec<Root>,
    /// The rounds to search end before this one.
    end: usize,
    /// Work handed out: by round, then first move, then image.
    next: AtomicU32,
}

/// Probes and ends are looked up this many at a time (after prefetching).
const BATCH: usize = 64;

/// A path to H1, to look up with every twist of a cell at its end.
#[derive(Clone, Copy)]
struct Probe {
    key: u64,
    /// Position in [`Worker::bases`].
    base: u32,
    /// A [`Group`] if there are no moves in `extra`, and a tail if there are.
    what: u32,
    /// Moves of H1 after it, but for the last, which is the twist of the cell on `axis`.
    extra: [u8; MAX_EXTRA],
    axis: u8,
}

/// A path to H1 to look up.
#[derive(Clone, Copy)]
struct End {
    state: Cube,
    /// The class hash, or for the filter, the cell hash for `axis`.
    key: u64,
    axis: u8,
    base: u32,
    tail: u32,
    extra: [u8; MAX_EXTRA],
}

const NO_MOVE: u8 = u8::MAX;

/// A state three moves from H1.
struct Base {
    state: Cube,
    /// Phase 1's moves to it, and the sequence filter's state after them.
    path: [u8; 16],
    f: usize,
}

struct Worker<'a, 's, K> {
    k: K,
    s: &'a TwoPhase<'s>,
    root: &'a Root,
    /// Moves in phase 1, and how many of H1 to add.
    a: usize,
    plus: usize,
    path: Vec<u8>,
    /// States that probes and ends waiting to be looked up go on from.
    bases: Vec<Base>,
    probes: Vec<Probe>,
    ends: Vec<End>,
    nodes: u64,
    stopped: bool,
}

impl<'a> TwoPhase<'a> {
    pub(crate) fn new(
        tables: &'a PhaseOne,
        k4: &'a DepthTable,
        ball: &'a H1Ball,
        shared: &'a Shared<'a>,
        original: Cube,
        rounds: Range<usize>,
    ) -> TwoPhase<'a> {
        let roots = distinct_images()[..IMAGES]
            .iter()
            .map(|v| {
                let start = if v.inverse {
                    original.inverse()
                } else {
                    original
                };
                let (state, frame) = start.conjugate(v.symmetry);
                let rank = K4Orientation.rank(&state);
                Root {
                    state,
                    frame,
                    inverse: v.inverse,
                    distance: k4
                        .exact_depth(&K4Orientation, &tables.all, rank)
                        .expect("K4 is connected"),
                }
            })
            .collect();
        TwoPhase {
            tables,
            k4: k4.mod3().expect("K4 is a Mod3 table"),
            ball,
            shared,
            original,
            roots,
            end: rounds.end,
            next: AtomicU32::new((rounds.start * N_MOVES * IMAGES) as u32),
        }
    }

    /// Takes work until none is left (`true`) or the search should stop. Also returns the
    /// number of paths and ends visited.
    #[inline(always)]
    pub(crate) fn run<K: Kernel>(&self, k: K) -> (bool, u64) {
        let Some(root) = self.roots.first() else {
            return (true, 0);
        };
        let mut w = Worker {
            k,
            s: self,
            root,
            a: 0,
            plus: 0,
            path: Vec::with_capacity(16),
            bases: Vec::with_capacity(BATCH),
            probes: Vec::with_capacity(4 * BATCH),
            ends: Vec::with_capacity(4 * BATCH),
            nodes: 0,
            stopped: false,
        };
        let finished = loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed) as usize;
            let (i, image) = (i / IMAGES, i % IMAGES);
            let Some(&(a, plus)) = ROUNDS[..self.end].get(i / N_MOVES) else {
                break true;
            };
            (w.a, w.plus, w.root) = (a, plus, &self.roots[image]);
            w.first(i % N_MOVES);
            w.flush();
            if w.stopped {
                break false;
            }
        };
        (finished, w.nodes)
    }
}

impl<K: Kernel> Worker<'_, '_, K> {
    /// The most moves phase 2 may take, or `None` if this round isn't worth it.
    #[inline(always)]
    fn budget(&self) -> Option<usize> {
        let best = usize::from(self.s.shared.best());
        let used = self.a + self.plus;
        let budget = best.checked_sub(used + 1)?;
        // With moves added, only ends beyond the reach of a round with fewer are new.
        (budget >= if self.plus > 0 { RADIUS } else { MIN_BUDGET }).then_some(budget.min(RADIUS))
    }

    /// The paths of `a` moves that start with move `m`.
    fn first(&mut self, m: usize) {
        let (t, root) = (self.s.tables, self.root);
        if self.budget().is_none() || usize::from(root.distance) > self.a {
            return;
        }
        let state = root.state.apply(t.all[m]);
        let rank = K4Orientation.rank(&state);
        let distance = DepthTable::decode_neighbor(root.distance, self.s.k4.get(rank));
        if usize::from(distance) >= self.a {
            return;
        }
        self.path.clear();
        self.path.push(m as u8);
        let f = t.filter.next(t.filter.start(), m);
        self.search(&state, rank as u32, distance, f, self.a - 1);
    }

    /// Goes on from a state `distance` from H1 (only right if `left` is over 5) to paths
    /// that reach it in `left` moves.
    fn search(&mut self, x: &Cube, rank: u32, distance: u8, f: usize, left: usize) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.search_body(x, rank, distance, f, left),
        )
    }

    #[inline(always)]
    fn search_body(&mut self, x: &Cube, rank: u32, distance: u8, f: usize, left: usize) {
        self.nodes += 1;
        if left == TAIL {
            self.tails(x, rank, f);
            return;
        }
        if self.stopped {
            return;
        }
        let t = self.s.tables;
        let mut moves = t.filter.mask(f);
        if left == TAIL + 1 {
            let Some(i) = t.within4.get(rank) else {
                return;
            };
            moves &= t.down[i];
            while moves != 0 {
                let i = moves.trailing_zeros() as usize;
                moves &= moves - 1;
                let y = self.k.then(x, &Move::cubes()[i]);
                let rank = K4Orientation.rank_with(self.k, &y) as u32;
                self.descend(&y, i, rank, 0, f, left);
            }
            return;
        }
        let k4 = self.s.k4;
        let ranks = t.step(rank);
        if left == TAIL + 2 {
            moves &= t.near_moves(&ranks);
        } else if usize::from(distance) + 2 > left {
            // Only a child's distance mod 3 is stored, and it differs from this one's by
            // at most 1: at `left` it must go down, and at `left - 1` not up.
            let closer = usize::from(distance) == left;
            let value = (distance + if closer { 2 } else { 1 }) % 3;
            moves &= self.children(k4.words, &ranks, value, closer);
        }
        while moves != 0 {
            let i = moves.trailing_zeros() as usize;
            moves &= moves - 1;
            let rank = ranks.0[i];
            let mut child = 0;
            if left == TAIL + 2 {
                if t.within4.get(rank).is_none() {
                    continue;
                }
            } else {
                child = DepthTable::decode_neighbor(distance, k4.get(u64::from(rank)));
            }
            let y = self.k.then(x, &Move::cubes()[i]);
            self.descend(&y, i, rank, child, f, left);
        }
    }

    #[inline(always)]
    fn descend(&mut self, y: &Cube, i: usize, rank: u32, distance: u8, f: usize, left: usize) {
        self.path.push(i as u8);
        let f = self.s.tables.filter.next(f, i);
        self.search(y, rank, distance, f, left - 1);
        self.path.pop();
    }

    /// The moves to coordinates whose stored value is `value`, or isn't.
    #[inline(always)]
    fn children(&self, words: &[u64], ranks: &Row, value: u8, equal: bool) -> u128 {
        #[cfg(target_arch = "x86_64")]
        if self.s.tables.simd {
            // SAFETY: the CPU has AVX-512, and ranks are in bounds of the K4 table.
            return unsafe { x86::mod3_moves(words, ranks, value, equal) };
        }
        let get = |r: u32| (words[r as usize >> 5] >> ((r & 31) * 2)) as u8 & 3;
        (0..N_MOVES)
            .filter(|&i| (get(ranks.0[i]) == value) == equal)
            .fold(0, |a, i| a | 1 << i)
    }

    /// Queues probes for the paths that go on from `x` with three listed moves.
    #[inline(always)]
    fn tails(&mut self, x: &Cube, rank: u32, f: usize) {
        let t = self.s.tables;
        let Some(range) = t.tail_index.get(rank) else {
            return;
        };
        if self.budget().is_none() {
            return;
        }
        let mut path = [0; 16];
        path[..self.path.len()].copy_from_slice(&self.path);
        let base = self.bases.len() as u32;
        self.bases.push(Base { state: *x, path, f });
        let (from, to) = t.group_ranges[range];
        for i in from..to {
            let g = &t.groups[i as usize];
            if self.plus == 0 {
                let mut tails = g.from..if g.alike { g.from + 1 } else { g.to };
                if tails.any(|tail| t.allows(f, tail)) {
                    let y = self.k.then(x, &g.state);
                    self.probe(&y, g.axis, base, i, [NO_MOVE; MAX_EXTRA]);
                }
                continue;
            }
            for tail in (g.from..g.to).filter(|&tail| t.allows(f, tail)) {
                let (moves, state) = &t.tails[tail as usize];
                let y = self.k.then(x, state);
                let f = t.filter.next(usize::from(moves[1]), usize::from(moves[2]));
                self.extend(&y, f, base, tail, [NO_MOVE; MAX_EXTRA], 0);
            }
        }
        if self.probes.len() >= BATCH || self.bases.len() >= BATCH {
            self.flush();
        }
    }

    /// Queues probes for the ways to add `plus` moves of H1 to `y`, `n` of which are in
    /// `extra`.
    fn extend(
        &mut self,
        y: &Cube,
        f: usize,
        base: u32,
        tail: u32,
        extra: [u8; MAX_EXTRA],
        n: usize,
    ) {
        let t = self.s.tables;
        let mut moves = t.filter.mask(f) & t.h1;
        if n + 1 == self.plus {
            for axis in 0..4 {
                if moves & t.axes[axis] != 0 {
                    self.probe(y, axis as u8, base, tail, extra);
                }
            }
            if self.probes.len() >= 2 * BATCH {
                // The bases stay, for what is still to come from this one.
                self.look_up();
            }
            return;
        }
        while moves != 0 && !self.stopped {
            let i = moves.trailing_zeros() as usize;
            moves &= moves - 1;
            let z = self.k.then(y, &Move::cubes()[i]);
            let mut extra = extra;
            extra[n] = i as u8;
            self.extend(&z, t.filter.next(f, i), base, tail, extra, n + 1);
        }
    }

    #[inline(always)]
    fn probe(&mut self, y: &Cube, axis: u8, base: u32, what: u32, extra: [u8; MAX_EXTRA]) {
        let key = y.cell_hash(usize::from(axis));
        self.s.ball.prefetch_cell(key);
        self.probes.push(Probe {
            key,
            base,
            what,
            extra,
            axis,
        });
    }

    fn flush(&mut self) {
        self.look_up();
        self.bases.clear();
    }

    /// Looks up the queued probes, then each path of those that hit.
    fn look_up(&mut self) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.look_up_body(),
        )
    }

    #[inline(always)]
    fn look_up_body(&mut self) {
        self.stopped |= self.s.shared.should_stop();
        self.nodes += self.probes.len() as u64;
        let Some(budget) = self.budget() else {
            self.probes.clear();
            return;
        };
        let (s, t) = (self.s, self.s.tables);
        for i in 0..self.probes.len() {
            let p = self.probes[i];
            if !s.ball.cell_within(p.key) {
                continue;
            }
            let b = &self.bases[p.base as usize];
            // A state within the table's radius is in the filter for every axis, so the
            // next axis rules most out. For a smaller budget there are exact sets.
            let axis = (usize::from(p.axis) + 1) % 4;
            let mut queue = |y: &Cube, tail, extra| {
                let key = if budget == RADIUS {
                    let key = y.cell_hash(axis);
                    s.ball.prefetch_cell(key);
                    key
                } else {
                    let key = y.class_hash();
                    s.ball.prefetch(budget, key);
                    key
                };
                self.ends.push(End {
                    state: *y,
                    axis: axis as u8,
                    key,
                    base: p.base,
                    tail,
                    extra,
                });
            };
            if self.plus == 0 {
                let g = &t.groups[p.what as usize];
                for tail in (g.from..g.to).filter(|&tail| t.allows(b.f, tail)) {
                    let y = self.k.then(&b.state, &t.tails[tail as usize].1);
                    queue(&y, tail, p.extra);
                }
                continue;
            }
            let (moves, state) = &t.tails[p.what as usize];
            let mut y = self.k.then(&b.state, state);
            let mut f = t.filter.next(usize::from(moves[1]), usize::from(moves[2]));
            for &i in &p.extra[..self.plus - 1] {
                y = self.k.then(&y, &Move::cubes()[usize::from(i)]);
                f = t.filter.next(f, usize::from(i));
            }
            let mut last = t.filter.mask(f) & t.h1 & t.axes[usize::from(p.axis)];
            while last != 0 {
                let i = last.trailing_zeros() as usize;
                last &= last - 1;
                let mut extra = p.extra;
                extra[self.plus - 1] = i as u8;
                queue(&self.k.then(&y, &Move::cubes()[i]), p.what, extra);
            }
        }
        self.probes.clear();
        for i in 0..self.ends.len() {
            let e = self.ends[i];
            let hit = if budget == RADIUS {
                let axis = usize::from(e.axis);
                s.ball.cell_within(e.key)
                    && s.ball.cell_within(e.state.cell_hash((axis + 1) % 4))
                    && s.ball.cell_within(e.state.cell_hash((axis + 2) % 4))
            } else {
                s.ball.within(budget, e.key)
            };
            if hit {
                self.finish(e, budget);
            }
        }
        self.ends.clear();
    }

    /// Solves an end that seems to be within `budget`, if it is, and reports the
    /// solution.
    #[cold]
    #[inline(never)]
    fn finish(&mut self, e: End, budget: usize) {
        let t = self.s.tables;
        let base = &self.bases[e.base as usize];
        let extra = e.extra.iter().take_while(|&&i| i != NO_MOVE);
        let mut path: Vec<Move> = base.path[..self.a - TAIL]
            .iter()
            .chain(&t.tails[e.tail as usize].0)
            .chain(extra)
            .map(|&i| t.all[usize::from(i)])
            .collect();
        if self.solve(&e.state, budget, &mut path) {
            let root = self.root;
            self.s
                .shared
                .report(&self.s.original, &path, root.frame, root.inverse);
        }
    }

    /// Adds a solution of at most `budget` moves to `path`, if there is one, following
    /// the sets inward.
    fn solve(&self, y: &Cube, mut budget: usize, path: &mut Vec<Move>) -> bool {
        let (ball, t) = (self.s.ball, self.s.tables);
        let key = y.class_hash();
        let most = budget;
        while budget > 0 && ball.within(budget - 1, key) {
            budget -= 1;
        }
        // It rarely is farther than it seems.
        for budget in budget..=most {
            if budget == 0 {
                if y.is_solved() {
                    return true;
                }
                continue;
            }
            for (i, &m) in t.all.iter().enumerate() {
                if t.h1 >> i & 1 == 0 {
                    continue;
                }
                let z = y.apply(m);
                if ball.within(budget - 1, z.class_hash()) {
                    path.push(m);
                    if self.solve(&z, budget - 1, path) {
                        return true;
                    }
                    path.pop();
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Every step the search relies on, against plain moves and ranks.
    #[test]
    fn phase_one_tables_agree_with_moves() {
        let t = PhaseOne::new();
        let plain = PhaseOne {
            simd: false,
            ..PhaseOne::new()
        };
        let rank = |c: &Cube| K4Orientation.rank(c) as u32;
        // Distances to H1 up to 4.
        let mut distance = HashMap::from([(0u32, 0u8)]);
        let mut layer = vec![0u32];
        for d in 1..=4 {
            let mut next = Vec::new();
            for r in layer {
                let c = K4Orientation.unrank(u64::from(r));
                for m in Move::all() {
                    let to = rank(&c.apply(m));
                    distance.entry(to).or_insert_with(|| {
                        next.push(to);
                        d
                    });
                }
            }
            layer = next;
        }
        assert_eq!(t.down.len(), distance.len());
        let mut c = Cube::SOLVED;
        for i in 0..2000 {
            if i % 6 == 0 {
                c = Cube::SOLVED;
            }
            c = c.apply(t.all[(i * i + i / 5) % N_MOVES]);
            let ranks = t.step(rank(&c));
            let near = t.near_moves(&ranks);
            assert_eq!(near, plain.near_moves(&ranks));
            for &m in &t.all {
                let to = rank(&c.apply(m));
                assert_eq!(ranks.0[m.index()], to);
                let within = distance.contains_key(&to);
                assert!(!within || near >> m.index() & 1 == 1);
                assert_eq!(t.within4.get(to).is_some(), within);
            }
        }
        // Tails lead into H1, and every coordinate up to 3 away in as many moves has some.
        for (i, &(from, to)) in t.group_ranges.iter().enumerate() {
            for g in &t.groups[from as usize..to as usize] {
                assert!(g.to - g.from <= 8);
                for (moves, state) in &t.tails[g.from as usize..g.to as usize] {
                    let c = Cube::SOLVED.apply_all(moves.iter().map(|&i| t.all[usize::from(i)]));
                    assert_eq!(c, *state);
                    assert_eq!(t.tail_index.get(rank(&c.inverse())), Some(i));
                    let axis = usize::from(g.axis);
                    assert_eq!(c.cell_hash(axis), g.state.cell_hash(axis));
                }
            }
        }
        println!("{} tails in {} groups", t.tails.len(), t.groups.len());
        for (r, d) in distance {
            assert!(d != 3 || t.tail_index.get(r).is_some());
        }
    }
}
