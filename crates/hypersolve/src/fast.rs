//! The fast solver: three phases `G → H1 → KI → solved`, searched jointly.
//!
//! Every phase-1 path of length `l1` that enters H1 is extended by every phase-2 path
//! of length `l2` that enters KI, and the resulting KI state is solved optimally inside
//! KI within whatever length remains under the best solution so far. Paths are tried
//! in rounds of increasing excess over the phase-1 and phase-2 optima.
//!
//! Each worker searches one symmetric image of the state. There are 48 distinct
//! searches (24 frame classes, with and without inversion; see [`image_class`]), and
//! workers beyond those partition an image's phase-1 endpoints. Workers share the
//! best length found.

use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use hypersolve_core::kernels::{self, Kernel, WithKernel};
use hypersolve_core::moves::to_moves;
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::symmetry::{invert_sequence, unmap_twists};
use hypersolve_core::{Cube, Move, N_MOVES, SignedPerm, Symmetry};
use hypersolve_tables::coord::{Coordinate, K4Orientation};
use hypersolve_tables::subgroup::{
    HiKiQuotient, KiIPieces, KiOPermITwist, KiPermutation, N_H1_MOVES, h1_moves, ki_moves,
};
use hypersolve_tables::table::{DepthTable, Mod3View, NibbleView};

use crate::stop::{Stop, StopOnPanic};
use crate::tables::FastTables;
use crate::two_phase::{PhaseOne, ROUNDS, TwoPhase};

/// When to stop searching.
#[derive(Clone, Debug)]
pub struct FastOptions {
    /// Worker threads.
    pub threads: usize,
    /// Distinct symmetric images to search (at most 48); `None` for one per thread.
    /// Threads beyond this partition the images' searches between them.
    pub images: Option<usize>,
    /// Stop after this long (the best solution so far is returned).
    pub time_limit: Option<Duration>,
    /// Stop as soon as a solution this short or shorter is found.
    pub target_length: Option<usize>,
    /// Only look for solutions of at most this many moves, from the start: the
    /// search prunes as if it had already found one of `max_length + 1`. If none
    /// exists within the solver's three-phase structure, the result has no
    /// solution (and `exhausted` once every structure is ruled out).
    pub max_length: Option<usize>,
    /// Stops the search when set (the best solution so far is returned).
    pub stop: Option<Stop>,
}

impl Default for FastOptions {
    fn default() -> Self {
        FastOptions {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            images: None,
            time_limit: Some(Duration::from_secs(1)),
            target_length: None,
            max_length: None,
            stop: None,
        }
    }
}

/// Result of a search.
#[derive(Clone, Debug)]
pub struct FastResult {
    /// The shortest solution found (empty for a solved state), or `None` if stopped
    /// before any was found.
    pub solution: Option<Vec<Move>>,
    /// Whether every worker exhausted its search space (the solution is the shortest
    /// any of the searched three-phase structures can give).
    pub exhausted: bool,
    pub nodes: u64,
    /// Nodes visited in each phase.
    pub phase_nodes: [u64; 3],
    /// KI states reached (phase-3 searches started or pruned at the root).
    pub phase3_roots: u64,
    pub elapsed: Duration,
}

pub(crate) struct Shared<'a> {
    best: AtomicU8,
    stop: AtomicBool,
    deadline: Option<Instant>,
    /// Set by another solver to stop this one.
    external_stop: Option<&'a AtomicBool>,
    /// Set by the caller ([`FastOptions::stop`]).
    user_stop: Option<&'a AtomicBool>,
    target: u8,
    found: Mutex<Option<Vec<Move>>>,
    #[allow(clippy::type_complexity)]
    on_solution: Mutex<&'a mut (dyn FnMut(&[Move]) + Send)>,
}

impl Shared<'_> {
    /// The length to beat; `u8::MAX` means none yet.
    #[inline(always)]
    pub(crate) fn best(&self) -> u8 {
        self.best.load(Ordering::Relaxed)
    }

    pub(crate) fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
            || self.deadline.is_some_and(|d| Instant::now() >= d)
            || self
                .external_stop
                .is_some_and(|x| x.load(Ordering::Relaxed))
            || self.user_stop.is_some_and(|x| x.load(Ordering::Relaxed))
    }

    /// Records a solution of an image of `original`, if it is the shortest yet.
    pub(crate) fn report(&self, original: &Cube, path: &[Move], frame: SignedPerm, inverse: bool) {
        let solution = map_back(path, frame, inverse);
        assert!(
            original.apply_all(solution.iter().copied()).is_solved(),
            "fast solver produced a wrong solution"
        );
        let len = path.len();
        let mut found = self.found.lock().unwrap();
        if len < usize::from(self.best()) {
            self.best.store(len as u8, Ordering::Relaxed);
            (self.on_solution.lock().unwrap())(&solution);
            *found = Some(solution);
            if len <= usize::from(self.target) {
                self.stop.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// How long the three-phase search runs before the two-phase one takes over, in seconds
/// times threads. It finds a solution of about 20 in that time, which the two-phase
/// search alone could be without for seconds.
const LEAD: f64 = 4.0;
/// The most of a time limit it may take.
const LEAD_SHARE: f64 = 0.25;

/// A symmetric image of the state to search: its conjugate by `symmetry`, of the
/// inverse state if `inverse`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub symmetry: Symmetry,
    pub inverse: bool,
}

/// Which of the 24 search classes a frame belongs to. Frames in one class give
/// identical sets of phase-1 paths and phase-2 endpoints (measured; see
/// docs/design/fast-solver.md). The class is fixed by the slot holding `w`, the sign
/// there, and the slot holding `z`; the phase-1 class is the slot of `w` alone.
pub fn image_class(s: Symmetry) -> usize {
    let sp = s.perm();
    let p = sp.perm();
    let w = p.iter().position(|&a| a == 3).expect("w is somewhere");
    let z = p.iter().position(|&a| a == 2).expect("z is somewhere");
    let z_rank = z - usize::from(z > w); // 0..3 among the other slots
    (w * 2 + usize::from(sp.neg() >> w & 1)) * 3 + z_rank
}

/// One image from each of the 24 classes, for the state and its inverse (48), ordered
/// so that each prefix of 8 covers all four phase-1 classes, with and without
/// inversion.
pub fn distinct_images() -> Vec<Image> {
    let mut reps: Vec<Option<Symmetry>> = vec![None; 24];
    for s in Symmetry::all() {
        let c = image_class(s);
        // Prefer rotations as representatives.
        if reps[c].is_none_or(|r| !r.is_rotation() && s.is_rotation()) {
            reps[c] = Some(s);
        }
    }
    let mut out = Vec::with_capacity(48);
    for j in 0..6 {
        for w in 0..4 {
            for inverse in [false, true] {
                let c = (w * 2 + j % 2) * 3 + j / 2;
                out.push(Image {
                    symmetry: reps[c].expect("every class is inhabited"),
                    inverse,
                });
            }
        }
    }
    out
}

/// A worker's share: phase-1 endpoints `i` of `image` with `i % parts == part`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub image: Image,
    pub part: u32,
    pub parts: u32,
}

/// Spreads `threads` workers over the first `images` distinct images, partitioning an
/// image's search when it has several workers.
pub fn plan(threads: usize, images: usize) -> Vec<Task> {
    let all = distinct_images();
    let threads = threads.max(1);
    let images = images.clamp(1, all.len()).min(threads);
    (0..threads)
        .map(|t| {
            let i = t % images;
            let parts = (threads - i).div_ceil(images) as u32;
            Task {
                image: all[i],
                part: (t / images) as u32,
                parts,
            }
        })
        .collect()
}

/// Moves of a solution of a conjugate image mapped back to the original state.
fn map_back(moves: &[Move], frame: SignedPerm, inverse: bool) -> Vec<Move> {
    let twists: Vec<_> = moves.iter().map(|m| m.twist()).collect();
    let (mapped, _) = to_moves(unmap_twists(&twists, frame));
    if inverse {
        invert_sequence(&mapped)
    } else {
        mapped
    }
}

/// Typed views of the tables, taken once per worker so lookups use constant shifts
/// and a plain slice (no per-probe encoding branch, division or `Arc` chase).
#[derive(Copy, Clone)]
struct Views<'a> {
    k4: Mod3View<'a>,
    h1_ki: NibbleView<'a>,
    ki_perm: NibbleView<'a>,
    ki_i: NibbleView<'a>,
    ki_o_it: NibbleView<'a>,
}

impl<'a> Views<'a> {
    fn new(t: &'a FastTables) -> Views<'a> {
        let nib = |t: &'a DepthTable| t.nibble().expect("nibble table");
        Views {
            k4: t.k4.mod3().expect("K4 is a Mod3 table"),
            h1_ki: nib(&t.h1_ki),
            ki_perm: nib(&t.ki_perm),
            ki_i: nib(&t.ki_i),
            ki_o_it: nib(&t.ki_o_it),
        }
    }
}

#[derive(Debug)]
/// Phase-2 moves allowed after a move on each cell (index 0..3 = I, R, U, F; 4 = none),
/// with their state permutations contiguous for batched application.
struct MoveLists {
    h1: [Box<[Move]>; 5],
    h1_cubes: [Box<[Cube]>; 5],
    /// All of `h1_moves()`, in the bit order of the descent masks.
    h1_all: Box<[Move]>,
    /// Descent-mask bits allowed after a move on each cell.
    h1_allowed: [u64; 5],
    /// Redundant sequences (see [`SequenceFilter`]): over all moves, whose positions
    /// are the move indices, for phase 1, and over `h1_all` for phase 2.
    all_filter: &'static SequenceFilter,
    h1_filter: SequenceFilter,
    /// Position in `h1_all` of each move (by index), or `u8::MAX`.
    h1_pos: [u8; N_MOVES],
}

impl MoveLists {
    fn new() -> MoveLists {
        let h1 = h1_moves();
        let after = |last: usize| -> Box<[Move]> {
            h1.iter().copied().filter(|&m| face_of(m) != last).collect()
        };
        let lists: [Box<[Move]>; 5] = std::array::from_fn(after);
        let cubes = std::array::from_fn(|i| lists[i].iter().map(|m| *m.cube()).collect());
        let h1_allowed = std::array::from_fn(|last| {
            h1.iter()
                .enumerate()
                .filter(|&(_, &m)| face_of(m) != last)
                .fold(0u64, |a, (j, _)| a | 1 << j)
        });
        let mut h1_pos = [u8::MAX; N_MOVES];
        for (j, m) in h1.iter().enumerate() {
            h1_pos[m.index()] = j as u8;
        }
        MoveLists {
            h1: lists,
            h1_cubes: cubes,
            all_filter: SequenceFilter::all(),
            h1_filter: SequenceFilter::new(&h1),
            h1_all: h1.into(),
            h1_allowed,
            h1_pos,
        }
    }
}

const MAX_LEN: usize = 64;
/// Phase-3 depth limit before any solution is known.
const UNBOUNDED_P3: u8 = 24;

struct Worker<'a, K> {
    k: K,
    t: &'a FastTables,
    v: Views<'a>,
    lists: &'a MoveLists,
    shared: &'a Shared<'a>,
    all: Box<[Move]>,
    ki: Box<[Move]>,
    path: Vec<Move>,
    original: Cube,
    frame: SignedPerm,
    inverse: bool,
    /// Extra phase-2 moves in the current round.
    excess2: u8,
    /// This worker handles phase-1 endpoints `i` with `i % parts == part`.
    part: u32,
    parts: u32,
    endpoints: u32,
    nodes: u64,
    /// Nodes per phase.
    phase_nodes: [u64; 3],
    phase3_roots: u64,
    /// When to hand over to the two-phase search.
    until: Option<Instant>,
    stopped: bool,
}

#[inline]
fn face_of(m: Move) -> usize {
    m.index() / 23
}

impl<K: Kernel> Worker<'_, K> {
    fn should_stop(&mut self) -> bool {
        if self.stopped {
            return true;
        }
        if self.nodes & 0xfff == 0 {
            self.stopped =
                self.shared.should_stop() || self.until.is_some_and(|t| Instant::now() >= t);
        }
        self.stopped
    }

    fn best(&self) -> u8 {
        self.shared.best()
    }

    fn last_face(&self) -> usize {
        self.path.last().map_or(usize::MAX, |&m| face_of(m))
    }

    /// The moves (bits by index) phase 1 may take next.
    #[inline(always)]
    fn phase1_allowed(&self) -> u128 {
        let f = &self.lists.all_filter;
        let p = &self.path;
        let at = |back: usize| p.len().checked_sub(back).map_or(f.none(), |i| p[i].index());
        f.after(at(2), at(1))
    }

    /// The phase-2 moves (bits by position in `h1_all`) allowed in filter state `f`;
    /// at the start of phase 2, also no move on the cell phase 1 ended on.
    #[inline(always)]
    fn phase2_allowed(&self, f: usize, slot: usize) -> u64 {
        let lists = self.lists;
        let mask = lists.h1_filter.mask(f) as u64;
        if f == lists.h1_filter.start() {
            mask & lists.h1_allowed[slot]
        } else {
            mask
        }
    }

    /// Searches in rounds of increasing *excess*: in round `r`, phase 1 takes `d1 + a`
    /// moves and phase 2 takes its optimum plus `r - a`, for every split `a`. This
    /// spreads the effort over many phase-1 paths instead of exhausting long phase-2
    /// extensions of the first one.
    fn run(&mut self, root: &Cube) -> bool {
        let r = K4Orientation.rank(root);
        let d1 = self
            .t
            .k4
            .exact_depth(&K4Orientation, &self.all, r)
            .expect("K4 is connected");
        for round in 0..MAX_LEN as u8 {
            // Phase 2 and 3 take at least one move each unless already solved.
            if d1 + round >= self.best() {
                return true;
            }
            for a in 0..=round {
                if d1 + a >= self.best() {
                    break;
                }
                self.excess2 = round - a;
                self.phase1(root, d1, d1 + a);
                if self.stopped {
                    return false;
                }
            }
        }
        true
    }

    /// Each recursive step goes through [`Kernel::enter`] so its body is compiled with
    /// the kernel tier's target features (2× on the phase-2 inner loop).
    fn phase1(&mut self, c: &Cube, h: u8, left: u8) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.phase1_body(c, h, left),
        )
    }

    #[inline(always)]
    fn phase1_body(&mut self, c: &Cube, h: u8, left: u8) {
        self.nodes += 1;
        self.phase_nodes[0] += 1;
        if h == 0 {
            if left == 0 {
                let i = self.endpoints;
                self.endpoints = self.endpoints.wrapping_add(1);
                if i % self.parts == self.part {
                    self.phase2_root(c);
                }
            }
            return;
        }
        if h > left || self.should_stop() {
            return;
        }
        let allowed = self.phase1_allowed();
        for i in 0..self.all.len() {
            let m = self.all[i];
            if allowed >> m.index() & 1 == 0 {
                continue;
            }
            let child = self.k.apply(c, m);
            let h2 = DepthTable::decode_neighbor(
                h,
                self.v.k4.get(K4Orientation.rank_with(self.k, &child)),
            );
            if h2 >= left {
                continue;
            }
            self.path.push(m);
            self.phase1(&child, h2, left - 1);
            self.path.pop();
            if self.stopped {
                return;
            }
        }
    }

    fn phase2_root(&mut self, c: &Cube) {
        let used = self.path.len() as u8;
        let x = HiKiQuotient.rank_with(self.k, c);
        let d2 = self.v.h1_ki.get(x);
        let l2 = d2 + self.excess2;
        if used + l2 < self.best() {
            self.phase2(c, x, d2, l2, self.lists.h1_filter.start());
        }
    }

    /// `x` is the H1/KI coordinate of `c`, `h` its exact phase-2 distance, and `f`
    /// the phase-2 sequence filter's state.
    fn phase2(&mut self, c: &Cube, x: u64, h: u8, left: u8, f: usize) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.phase2_body(c, x, h, left, f),
        )
    }

    #[inline(always)]
    fn phase2_body(&mut self, c: &Cube, x: u64, h: u8, left: u8, f: usize) {
        self.nodes += 1;
        self.phase_nodes[1] += 1;
        if h == 0 {
            if left == 0 {
                self.phase3_root(c);
            }
            return;
        }
        if h > left || self.should_stop() {
            return;
        }
        let last = self.last_face();
        let lists = self.lists;
        let slot = last.min(4);
        if left == h {
            // No slack (98% of nodes): only moves that lower the exact distance
            // continue, and the descent mask lists them. About 2 of 30 survive.
            // (Prefetching the survivors' masks first measured slower: 285 against
            // 350 Mnodes/s; SMT already hides the misses.)
            if h == 1 {
                self.phase2_last(c, x, slot, f);
                return;
            }
            let mut mask = self.t.h1_ki_descent.get(x) & self.phase2_allowed(f, slot);
            while mask != 0 {
                let j = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let m = lists.h1_all[j];
                let child = self.k.apply(c, m);
                let y = HiKiQuotient.rank_with(self.k, &child);
                self.path.push(m);
                self.phase2(&child, y, h - 1, left - 1, lists.h1_filter.next(f, j));
                self.path.pop();
                if self.stopped {
                    return;
                }
            }
            return;
        }
        self.phase2_slack(c, left, slot, f);
    }

    /// A phase-2 node one move from KI with no slack: its descending moves lead to KI
    /// states, checked here as phase-3 roots (still counted as phase-2 nodes).
    #[inline(always)]
    fn phase2_last(&mut self, c: &Cube, x: u64, slot: usize, f: usize) {
        let lists = self.lists;
        let mut mask = self.t.h1_ki_descent.get(x) & self.phase2_allowed(f, slot);
        while mask != 0 {
            let j = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let m = lists.h1_all[j];
            let child = self.k.apply(c, m);
            self.nodes += 1;
            self.phase_nodes[1] += 1;
            if self.root_rejected(&child) {
                self.phase3_roots += 1;
                continue;
            }
            self.path.push(m);
            self.phase3_root(&child);
            self.path.pop();
            if self.stopped {
                return;
            }
        }
    }

    /// Phase-2 children of a node with slack (under 2% of nodes). Out of line with its
    /// own trampoline, so that its 1 KiB of child arrays stays off the stack frames of
    /// the hot path.
    #[inline(never)]
    fn phase2_slack(&mut self, c: &Cube, left: u8, slot: usize, f: usize) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.phase2_slack_body(c, left, slot, f),
        )
    }

    #[inline(always)]
    fn phase2_slack_body(&mut self, c: &Cube, left: u8, slot: usize, f: usize) {
        // Children may also keep or raise the distance: all children and their ranks
        // in two batched kernel calls (0.7 ns a child with AVX-512, against 4.7 one
        // at a time), then the table lookups.
        let lists = self.lists;
        let (moves, cubes) = (&lists.h1[slot], &lists.h1_cubes[slot]);
        let n = moves.len();
        let mut children = [Cube::SOLVED; N_H1_MOVES];
        let mut ranks = [0u64; N_H1_MOVES];
        self.k.then_batch(c, cubes, &mut children[..n]);
        HiKiQuotient.rank_batch(self.k, &children[..n], &mut ranks[..n]);
        let allowed = self.phase2_allowed(f, slot);
        for i in 0..n {
            let j = usize::from(lists.h1_pos[moves[i].index()]);
            if allowed >> j & 1 == 0 {
                continue;
            }
            let h2 = self.v.h1_ki.get(ranks[i]);
            if h2 >= left {
                continue;
            }
            self.path.push(moves[i]);
            self.phase2(
                &children[i],
                ranks[i],
                h2,
                left - 1,
                lists.h1_filter.next(f, j),
            );
            self.path.pop();
            if self.stopped {
                return;
            }
        }
    }

    /// The KI bound if it is at most `limit`, else `None`. The small table is read
    /// first and the large ones (DRAM misses) only while the bound still fits.
    #[inline(always)]
    fn h3_within(&self, c: &Cube, limit: u8) -> Option<u8> {
        let a = self.v.ki_o_it.get(KiOPermITwist.rank(c));
        if a > limit {
            return None;
        }
        self.h3_within_after(c, a, limit)
    }

    /// [`Worker::h3_within`] given the O-permutation × I-twist bound `a ≤ limit`.
    #[inline(always)]
    fn h3_within_after(&self, c: &Cube, a: u8, limit: u8) -> Option<u8> {
        let t = self.v;
        let b = a.max(t.ki_perm.get(KiPermutation.rank(c)));
        if b > limit {
            return None;
        }
        let h = b.max(t.ki_i.get(KiIPieces.rank(c)));
        (h <= limit).then_some(h)
    }

    /// Whether the near table rules out a phase-3 root one move past `path`, inline
    /// and without a call: almost every root ends here.
    #[inline(always)]
    fn root_rejected(&self, c: &Cube) -> bool {
        let best = self.best();
        if best == u8::MAX {
            return false;
        }
        let budget = best.saturating_sub(self.path.len() as u8 + 2);
        let near = &self.t.ki_o_it_near;
        budget <= near.limit()
            && near
                .get(KiOPermITwist.key_with(self.k, c))
                .is_none_or(|a| a > budget)
    }

    /// Through [`Kernel::enter`] so that its rank computations get the kernel's
    /// target features (POPCNT) even when it is not inlined into phase 2.
    fn phase3_root(&mut self, c: &Cube) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.phase3_root_body(c),
        )
    }

    #[inline(always)]
    fn phase3_root_body(&mut self, c: &Cube) {
        self.phase3_roots += 1;
        let used = self.path.len() as u8;
        let best = self.best();
        let budget = if best == u8::MAX {
            UNBOUNDED_P3
        } else {
            best.saturating_sub(used + 1)
        };
        // Nearly every root is rejected here. With a small budget the first bound
        // comes from the L2-sized near table instead of the 5.5 MB one.
        let near = &self.t.ki_o_it_near;
        let found = if budget <= near.limit() {
            near.get(KiOPermITwist.key_with(self.k, c))
                .filter(|&a| a <= budget)
                .and_then(|a| self.h3_within_after(c, a, budget))
        } else {
            self.h3_within(c, budget)
        };
        let Some(h) = found else {
            return;
        };
        let base = self.path.len();
        for bound in h..=budget {
            if self.phase3(c, h, bound) {
                self.report();
                self.path.truncate(base);
                return;
            }
            if self.stopped || used + bound + 1 >= self.best() {
                return;
            }
        }
    }

    fn phase3(&mut self, c: &Cube, h: u8, left: u8) -> bool {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.phase3_body(c, h, left),
        )
    }

    #[inline(always)]
    fn phase3_body(&mut self, c: &Cube, h: u8, left: u8) -> bool {
        self.nodes += 1;
        self.phase_nodes[2] += 1;
        if h == 0 && c.is_solved() {
            return true;
        }
        if h > left || left == 0 || self.should_stop() {
            return false;
        }
        let last = self.last_face();
        for i in 0..self.ki.len() {
            let m = self.ki[i];
            if face_of(m) == last {
                continue;
            }
            let child = self.k.apply(c, m);
            // `left > 0` here, so children need a bound of at most `left - 1`.
            let Some(h2) = self.h3_within(&child, left - 1) else {
                continue;
            };
            self.path.push(m);
            if self.phase3(&child, h2, left - 1) {
                return true; // keep the path for `report`, which truncates it
            }
            self.path.pop();
        }
        false
    }

    /// Records the solution in `path`.
    fn report(&mut self) {
        self.shared
            .report(&self.original, &self.path, self.frame, self.inverse);
    }
}

/// The fast solver.
#[derive(Debug)]
pub struct FastSolver {
    tables: FastTables,
    lists: MoveLists,
    /// For the two-phase search, if it has its table.
    phase_one: Option<PhaseOne>,
}

struct Job<'a> {
    tables: &'a FastTables,
    lists: &'a MoveLists,
    shared: &'a Shared<'a>,
    original: Cube,
    task: Task,
    two_phase: Option<(&'a TwoPhase<'a>, Instant)>,
}

impl WithKernel for Job<'_> {
    type Output = ([u64; 3], u64, bool);

    fn run<K: Kernel>(self, k: K) -> ([u64; 3], u64, bool) {
        let v = self.task.image;
        let start = if v.inverse {
            self.original.inverse()
        } else {
            self.original
        };
        let (root, frame) = start.conjugate(v.symmetry);
        let mut w = Worker {
            k,
            t: self.tables,
            v: Views::new(self.tables),
            lists: self.lists,
            shared: self.shared,
            all: Move::all().collect(),
            ki: ki_moves().into(),
            path: Vec::with_capacity(MAX_LEN),
            original: self.original,
            frame,
            inverse: v.inverse,
            excess2: 0,
            part: self.task.part,
            parts: self.task.parts,
            endpoints: 0,
            nodes: 0,
            phase_nodes: [0; 3],
            phase3_roots: 0,
            until: self.two_phase.map(|t| t.1),
            stopped: false,
        };
        let mut exhausted = w.run(&root);
        let mut ends = 0;
        if let Some((search, _)) = self.two_phase
            && !exhausted
            && !self.shared.should_stop()
        {
            let finished;
            (finished, ends) = search.run(k);
            if finished {
                // All that is left are solutions with a long phase 1 or 2, which the
                // three phases get to in the end.
                (w.until, w.stopped) = (None, false);
                w.path.clear();
                w.endpoints = 0;
                exhausted = w.run(&root);
            }
        }
        w.phase_nodes[0] += ends;
        (w.phase_nodes, w.phase3_roots, exhausted)
    }
}

struct Rounds<'a>(&'a TwoPhase<'a>);

impl WithKernel for Rounds<'_> {
    type Output = ();

    fn run<K: Kernel>(self, k: K) {
        self.0.run(k);
    }
}

impl FastSolver {
    pub fn new(tables: FastTables) -> FastSolver {
        FastSolver {
            phase_one: tables.h1_ball.is_some().then(PhaseOne::new),
            tables,
            lists: MoveLists::new(),
        }
    }

    pub fn tables(&self) -> &FastTables {
        &self.tables
    }

    /// Searches for short solutions of `cube`, calling `on_solution` with each strictly
    /// shorter one as it is found.
    pub fn solve_with(
        &self,
        cube: &Cube,
        options: &FastOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
    ) -> FastResult {
        let start = Instant::now();
        if cube.is_solved() {
            on_solution(&[]);
            return FastResult {
                solution: Some(Vec::new()),
                exhausted: true,
                nodes: 0,
                phase_nodes: [0; 3],
                phase3_roots: 0,
                elapsed: start.elapsed(),
            };
        }
        let images = options.images.unwrap_or(options.threads);
        self.solve_tasks(cube, &plan(options.threads, images), options, on_solution)
    }

    /// Like [`FastSolver::solve_with`] with an explicit work assignment (for
    /// experiments).
    #[doc(hidden)]
    pub fn solve_tasks(
        &self,
        cube: &Cube,
        tasks: &[Task],
        options: &FastOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
    ) -> FastResult {
        self.run(cube, tasks, options, on_solution, None)
    }

    /// [`FastSolver::solve_with`], also stopping when `stop` is set.
    pub(crate) fn solve_until(
        &self,
        cube: &Cube,
        options: &FastOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
        stop: &AtomicBool,
    ) -> FastResult {
        if cube.is_solved() {
            return self.solve_with(cube, options, on_solution);
        }
        let images = options.images.unwrap_or(options.threads);
        let tasks = plan(options.threads, images);
        self.run(cube, &tasks, options, on_solution, Some(stop))
    }

    fn run(
        &self,
        cube: &Cube,
        tasks: &[Task],
        options: &FastOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
        external_stop: Option<&AtomicBool>,
    ) -> FastResult {
        let start = Instant::now();
        let shared = Shared {
            // `best` is the length to beat; u8::MAX means none yet.
            best: AtomicU8::new(options.max_length.map_or(u8::MAX, |m| m.min(253) as u8 + 1)),
            stop: AtomicBool::new(false),
            deadline: options.time_limit.and_then(|d| start.checked_add(d)),
            external_stop,
            user_stop: options.stop.as_ref().map(Stop::flag),
            target: options.target_length.map_or(0, |t| t.min(254) as u8),
            found: Mutex::new(None),
            on_solution: Mutex::new(on_solution),
        };
        let two_phase = self.phase_one.as_ref().map(|t| {
            let ball = self.tables.h1_ball.as_ref().expect("loaded with it");
            let lead = Duration::from_secs_f64(LEAD / tasks.len().max(1) as f64);
            let lead = options
                .time_limit
                .map_or(lead, |t| lead.min(t.mul_f64(LEAD_SHARE)));
            let search = TwoPhase::new(t, &self.tables.k4, ball, &shared, *cube, 0..ROUNDS.len());
            (search, start + lead)
        });
        let two_phase = two_phase.as_ref().map(|(search, until)| (search, *until));
        let mut phase_nodes = [0u64; 3];
        let mut phase3_roots = 0;
        let all_exhausted = std::thread::scope(|scope| {
            let handles: Vec<_> = tasks
                .iter()
                .map(|&task| {
                    let job = Job {
                        tables: &self.tables,
                        lists: &self.lists,
                        shared: &shared,
                        original: *cube,
                        task,
                        two_phase,
                    };
                    let stop = &shared.stop;
                    scope.spawn(move || {
                        let _guard = StopOnPanic(stop);
                        kernels::dispatch(job)
                    })
                })
                .collect();
            handles.into_iter().fold(true, |acc, h| {
                let (nodes, roots, exhausted) = h.join().expect("solver worker panicked");
                phase3_roots += roots;
                for (total, n) in phase_nodes.iter_mut().zip(nodes) {
                    *total += n;
                }
                acc && exhausted
            })
        });
        FastResult {
            solution: shared.found.lock().unwrap().take(),
            exhausted: all_exhausted,
            nodes: phase_nodes.iter().sum(),
            phase_nodes,
            phase3_roots,
            elapsed: start.elapsed(),
        }
    }

    /// The best solution shorter than `best` that some rounds of the two-phase search give, on
    /// this thread. For trying many states a little each. `None` without the table for it.
    pub(crate) fn solve_rounds(
        &self,
        cube: &Cube,
        best: usize,
        rounds: Range<usize>,
        deadline: Option<Instant>,
        stop: Option<&Stop>,
    ) -> Option<Vec<Move>> {
        let phase_one = self.phase_one.as_ref()?;
        let ball = self.tables.h1_ball.as_ref()?;
        let mut ignore = |_: &[Move]| {};
        let shared = Shared {
            best: AtomicU8::new(best.min(254) as u8),
            stop: AtomicBool::new(false),
            deadline,
            external_stop: None,
            user_stop: stop.map(Stop::flag),
            target: 0,
            found: Mutex::new(None),
            on_solution: Mutex::new(&mut ignore),
        };
        let search = TwoPhase::new(phase_one, &self.tables.k4, ball, &shared, *cube, rounds);
        kernels::dispatch(Rounds(&search));
        shared.found.lock().unwrap().take()
    }

    /// Whether [`FastSolver::solve_rounds`] can find anything.
    pub(crate) fn has_two_phase(&self) -> bool {
        self.phase_one.is_some()
    }

    /// Searches for a short solution of `cube`.
    pub fn solve(&self, cube: &Cube, options: &FastOptions) -> FastResult {
        self.solve_with(cube, options, &mut |_| {})
    }
}

const _: () = assert!(N_MOVES == 92);

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::symmetry::map_twists;

    #[test]
    fn images_cover_every_class() {
        let v = distinct_images();
        assert_eq!(v.len(), 48);
        for inverse in [false, true] {
            let classes: std::collections::BTreeSet<usize> = v
                .iter()
                .filter(|i| i.inverse == inverse)
                .map(|i| image_class(i.symmetry))
                .collect();
            assert_eq!(classes.len(), 24);
        }
        // Each prefix of 8 covers the four phase-1 classes (slot of w) both ways.
        for chunk in v.chunks(8) {
            let w: std::collections::BTreeSet<(usize, bool)> = chunk
                .iter()
                .map(|i| (image_class(i.symmetry) / 6, i.inverse))
                .collect();
            assert_eq!(w.len(), 8);
        }
    }

    #[test]
    fn plan_partitions_threads() {
        let p = plan(16, 8);
        assert_eq!(p.len(), 16);
        assert!(p.iter().all(|t| t.parts == 2));
        let p = plan(5, 2);
        assert_eq!(p.iter().filter(|t| t.image == p[0].image).count(), 3);
        assert!(
            p.iter()
                .filter(|t| t.image == p[0].image)
                .all(|t| t.parts == 3)
        );
        assert!(
            p.iter()
                .filter(|t| t.image == p[1].image)
                .all(|t| t.parts == 2)
        );
    }

    #[test]
    fn solutions_of_images_map_back() {
        let scramble: Vec<Move> = (0..30)
            .map(|i| Move::all().nth((i * 37 + 5) % 92).unwrap())
            .collect();
        let x = Cube::SOLVED.apply_all(scramble.iter().copied());
        for v in distinct_images() {
            let start = if v.inverse { x.inverse() } else { x };
            let (image, frame) = start.conjugate(v.symmetry);
            // A known solution of `start`: X is solved by the inverse scramble, X⁻¹ by
            // the scramble itself.
            let base = if v.inverse {
                scramble.clone()
            } else {
                invert_sequence(&scramble)
            };
            let twists: Vec<_> = base.iter().map(|m| m.twist()).collect();
            let (for_image, _) = to_moves(map_twists(&twists, frame));
            assert!(image.apply_all(for_image.iter().copied()).is_solved());
            let back = map_back(&for_image, frame, v.inverse);
            assert!(x.apply_all(back.iter().copied()).is_solved(), "{v:?}");
        }
    }
}
