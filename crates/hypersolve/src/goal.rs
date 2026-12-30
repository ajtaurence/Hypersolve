//! Short and shortest sequences to a goal that leaves some of the puzzle open ([`Goal`]).
//!
//! The tables of the other solvers hold distances to solved, which say little about how
//! far such a goal is, so [`GoalSolver`] makes its own for each problem. That takes about
//! a second.
//!
//! Sequences are made from the end: a node is what a sequence does to the solved puzzle,
//! and its children put a move before it. What the goal then wants at a position only
//! depends on the piece that the sequence brings there. So the fewest moves until three
//! positions look right is a small table (`Bound`), and the most any of them says is a
//! bound on the distance. From the other side, a table holds what the states near the start
//! look like once all that the goal isn't about is wiped (`Near`). A sequence that starts
//! where such a state is wanted is finished by walking down its distances.
//!
//! - [`GoalSolver::solve`] goes through one length after another, for the shortest
//!   sequences and proven lower bounds. If there are few enough ways to fill in what is open,
//!   the [`OptimalSolver`] can search each of them, which is far quicker.
//! - [`GoalSolver::improve`] goes on from the most promising nodes of each length only,
//!   more of them each time, for short sequences where a search of them all is hopeless.
//!   That finds little if the goal is far. Then it fills in what is open at random, many
//!   times, and has the [`FastSolver`] try each for a moment.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hypersolve_core::a4::MUL;
use hypersolve_core::goal::{BYTES, Backward, Fillings, Keys, Towards};
use hypersolve_core::moves::to_moves;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Goal, Move, N_MOVES, SignedPerm};
use hypersolve_tables::h1_ball::RADIUS;
use rand::rngs::ThreadRng;

use crate::fast::{FastOptions, FastSolver};
use crate::optimal::{DistanceTable, OptimalOptions, OptimalResult, OptimalSolver};
use crate::stop::{Stop, StopOnPanic};
use crate::two_phase::ROUNDS;

/// Tables over three positions. More cut fewer nodes than they cost.
const BOUNDS: usize = 8;

/// Layers of a [`Bound`] larger than this aren't expanded: what is left is one move farther
/// at least.
const LARGEST_LAYER: usize = 400_000;

/// The most states looked at to extend [`Near`] by a layer.
/// Tests use a small table, to be quick and to search beyond it.
const LARGEST_NEAR: usize = if cfg!(test) { 40_000 } else { 40_000_000 };

/// With more ways to fill in what is open, they aren't searched one by one.
const MOST_WAYS: usize = 1 << 16;

/// Lengths whose search takes fewer nodes than this are searched as they are.
const QUICK: f64 = 1e7;

/// How many times as long as the length before it one takes to search, about.
const GROWTH: f64 = 45.0;

/// How many nodes the optimal solver searches in the time this one searches one.
const OPTIMAL_SPEED: f64 = 4.0;

/// The least time to spend at once on filling in what is open.
const FILL_TIME: Duration = Duration::from_millis(300);

/// Sequences this short are hardly found by filling in what is open.
const FILL_ABOVE: usize = 9;

/// With this many ways to fill in what is open or fewer, each is searched in full.
const FEW: usize = 8;
/// For how long at once.
const FEW_TIME: Duration = Duration::from_secs(1);

/// The rounds of the two-phase search that take a few milliseconds at most.
const QUICK_ROUNDS: usize = 4;

/// After this many states in a row that have been searched in full, all have been.
const ALL_TRIED: usize = 10_000;

/// How many states filled in to remember the search of.
const MOST_TRIED: usize = 1 << 21;

/// More threads than this are of no use.
const MOST_THREADS: usize = 1024;

/// The longest sequences searched for.
const MAX_LENGTH: usize = 64;

/// What each move, put before a sequence, does to each byte of the state it leads to.
/// By the index of the move's inverse, since that is how sequences are filtered.
type Prepend = Box<[[u8; N_MOVES]; BYTES]>;

fn prepend() -> Prepend {
    let mut t = Box::new([[0; N_MOVES]; BYTES]);
    for (b, row) in t.iter_mut().enumerate() {
        for (x, m) in row.iter_mut().zip(Move::all()) {
            let c = m.inverse().cube();
            let p = b as u8 & 15;
            *x = c.piece_at(p) | MUL[b >> 4][usize::from(c.orientation_at(p).index())] << 4;
        }
    }
    t
}

/// The move put before a sequence by index `i` of [`Prepend`].
#[inline(always)]
fn put_before(i: usize) -> Move {
    Move::new(i as u8).expect("an index of a move").inverse()
}

/// The set bits of a mask.
fn bits(mut mask: u128) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (mask != 0).then(|| {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            i
        })
    })
}

/// The fewest moves until three positions look right, whatever the others do.
struct Bound {
    at: [usize; 3],
    table: Vec<u8>,
}

#[inline(always)]
fn index(a: u8, b: u8, c: u8) -> usize {
    (usize::from(a) * BYTES + usize::from(b)) * BYTES + usize::from(c)
}

impl Bound {
    /// `None` if they can't.
    fn new(goal: &Backward, at: [usize; 3], prepend: &Prepend) -> Option<Bound> {
        const UNSEEN: u8 = u8::MAX;
        let mut table = vec![UNSEEN; BYTES.pow(3)];
        // Moves leave the piece at the last position alone.
        let bytes = || (0..BYTES as u8).filter(|b| b & 15 != 15);
        let other = |a: u8, b: u8| (a ^ b) & 15 != 0;
        let both = |a: &[u64; 3], b: &[u64; 3]| [a[0] & b[0], a[1] & b[1], a[2] & b[2]];
        let mut frontier = Vec::new();
        for a in bytes() {
            for b in bytes().filter(|&b| other(a, b)) {
                let ab = both(goal.matches(at[0], a), goal.matches(at[1], b));
                if ab == [0; 3] {
                    continue;
                }
                for c in bytes().filter(|&c| other(a, c) && other(b, c)) {
                    if both(&ab, goal.matches(at[2], c)) != [0; 3] {
                        table[index(a, b, c)] = 0;
                        frontier.push([a, b, c]);
                    }
                }
            }
        }
        if frontier.is_empty() {
            return None;
        }
        let mut d = 0;
        while !frontier.is_empty() && frontier.len() <= LARGEST_LAYER {
            d += 1;
            let mut next = Vec::new();
            for x in frontier {
                let [a, b, c] = x.map(|b| &prepend[usize::from(b)]);
                for ((&a, &b), &c) in a.iter().zip(b).zip(c) {
                    let slot = &mut table[index(a, b, c)];
                    if *slot == UNSEEN {
                        *slot = d;
                        next.push([a, b, c]);
                    }
                }
            }
            frontier = next;
        }
        for x in &mut table {
            *x = (*x).min(d + 1);
        }
        Some(Bound { at, table })
    }

    /// Its three rows of `prepend` for the children of `y`.
    #[inline(always)]
    fn rows<'a>(&self, prepend: &'a Prepend, y: &[u8; 16]) -> [&'a [u8; N_MOVES]; 3] {
        self.at.map(|p| &prepend[usize::from(y[p])])
    }
}

/// Up to [`BOUNDS`] triples of the positions something is wanted at (and others, if those
/// are too few), using them evenly and sharing few pairs.
fn triples(wanted: &[usize]) -> Vec<[usize; 3]> {
    let mut spots = wanted.to_vec();
    let others = (0..15).filter(|p| !wanted.contains(p));
    spots.extend(others.take(3usize.saturating_sub(wanted.len())));
    let mut all = Vec::new();
    for (i, &a) in spots.iter().enumerate() {
        for (j, &b) in spots.iter().enumerate().skip(i + 1) {
            all.extend(spots[j + 1..].iter().map(|&c| [a, b, c]));
        }
    }
    let mut out: Vec<[usize; 3]> = Vec::new();
    while out.len() < BOUNDS && !all.is_empty() {
        let shared = |x: &[usize; 3], t: &[usize; 3]| t.iter().filter(|p| x.contains(p)).count();
        let cost = |x: &[usize; 3]| {
            let shared: Vec<usize> = out.iter().map(|t| shared(x, t)).collect();
            (
                shared.iter().sum::<usize>(),
                shared.iter().filter(|&&n| n >= 2).count(),
            )
        };
        let best = (0..all.len())
            .min_by_key(|&i| cost(&all[i]))
            .expect("some are left");
        out.push(all.swap_remove(best));
    }
    out
}

/// The distances from the start of the states near it, by their keys ([`Keys`]).
struct Near {
    /// Part of a key and the distance plus one, or 0. A state can seem to be here that
    /// isn't, but one that is here is found.
    slots: Vec<AtomicU32>,
    radius: u8,
}

impl Near {
    fn new(starts: &[Cube], keys: &Keys, threads: usize) -> Near {
        // By whole keys while layers are small, since a state missed would hide those
        // behind it.
        let mut seen = HashSet::new();
        let mut layers: Vec<Vec<(u128, Cube)>> = Vec::new();
        let mut frontier = Vec::new();
        for &x in starts {
            let key = keys.of_state(&x);
            if seen.insert(key) {
                frontier.push((key, x));
            }
        }
        while frontier.len() * N_MOVES <= LARGEST_NEAR / 32 && !frontier.is_empty() {
            let mut next = Vec::new();
            for (_, x) in &frontier {
                for m in Move::cubes() {
                    let x = x.then(m);
                    let key = keys.of_state(&x);
                    if seen.insert(key) {
                        next.push((key, x));
                    }
                }
            }
            layers.push(std::mem::replace(&mut frontier, next));
        }
        // The last layer only goes into the table. At least a quarter of its moves follow one
        // of the same cell and lead nowhere new, if there was a move before.
        let last = frontier.len() * N_MOVES;
        let expand = last <= LARGEST_NEAR;
        let new = if layers.is_empty() {
            last
        } else {
            last / 4 * 3
        };
        let states = seen.len() + if expand { new } else { 0 };
        let size = (states / 4 * 5).max(16).next_power_of_two();
        layers.push(frontier);
        let near = Near {
            slots: (0..size).map(|_| AtomicU32::new(0)).collect(),
            radius: (layers.len() - 1) as u8 + u8::from(expand),
        };
        for (d, layer) in layers.iter().enumerate() {
            for (key, _) in layer {
                near.insert(*key as u64, d as u8);
            }
        }
        debug_assert!(near.radius < 15, "distances have four bits");
        let frontier = &layers[layers.len() - 1];
        if expand && !frontier.is_empty() {
            let near = &near;
            std::thread::scope(|s| {
                for part in frontier.chunks(frontier.len().div_ceil(threads)) {
                    s.spawn(move || {
                        for (_, x) in part {
                            for m in Move::cubes() {
                                near.insert(keys.of_state(&x.then(m)) as u64, near.radius);
                            }
                        }
                    });
                }
            });
        }
        near
    }

    #[inline(always)]
    fn slot(&self, key: u64) -> usize {
        (key >> 32) as usize & (self.slots.len() - 1)
    }

    /// Adds a state unless it is there. States must come in order of distance.
    fn insert(&self, key: u64, distance: u8) {
        let tag = (key as u32) << 4;
        let mut i = self.slot(key);
        loop {
            let mut x = self.slots[i].load(Ordering::Relaxed);
            if x == 0 {
                let new = tag | u32::from(distance + 1);
                match self.slots[i].compare_exchange(0, new, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => return,
                    Err(other) => x = other,
                }
            }
            if x & !15 == tag {
                return;
            }
            i = (i + 1) & (self.slots.len() - 1);
        }
    }

    /// The distance of a state, if it is within the radius.
    #[inline(always)]
    fn get(&self, key: u64) -> Option<u8> {
        let tag = (key as u32) << 4;
        let mut i = self.slot(key);
        loop {
            let x = self.slots[i].load(Ordering::Relaxed);
            if x == 0 {
                return None;
            }
            if x & !15 == tag {
                return Some((x & 15) as u8 - 1);
            }
            i = (i + 1) & (self.slots.len() - 1);
        }
    }
}

/// Where sequences start.
#[derive(Debug)]
enum Start {
    State(Oracle),
    /// Any state that meets a goal, and for checking sequences from there.
    Open(Goal, Box<Towards>),
}

/// Finds sequences that take a state to a goal, or some state that meets one goal to one
/// that meets another.
pub struct GoalSolver {
    start: Start,
    goal: Goal,
    back: Backward,
    /// The positions something is wanted at, without the one that moves leave alone.
    wanted: Vec<usize>,
    prepend: Prepend,
    bounds: Vec<Bound>,
    near: Option<Near>,
    /// Over the inverses of moves, since sequences are made from the end.
    filter: &'static SequenceFilter,
}

impl std::fmt::Debug for GoalSolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoalSolver")
            .field("goal", &self.goal)
            .field("near", &self.near.as_ref().map(|n| n.radius))
            .finish_non_exhaustive()
    }
}

/// What the threads of a search share.
struct Shared<'a> {
    stop: AtomicBool,
    timed_out: AtomicBool,
    deadline: Option<Instant>,
    user_stop: Option<&'a AtomicBool>,
    wanted: usize,
    found: Mutex<Vec<Vec<Move>>>,
    #[allow(clippy::type_complexity)]
    on_solution: Mutex<&'a mut (dyn FnMut(&[Move]) + Send)>,
}

impl Shared<'_> {
    fn check(&self) -> bool {
        if self.deadline.is_some_and(|d| Instant::now() >= d)
            || self.user_stop.is_some_and(|s| s.load(Ordering::Relaxed))
        {
            self.timed_out.store(true, Ordering::Relaxed);
            self.stop.store(true, Ordering::Relaxed);
        }
        self.stop.load(Ordering::Relaxed)
    }

    /// Records sequences to the goal, of the length being searched.
    fn add(&self, paths: Vec<Vec<Move>>) {
        let mut all = self.found.lock().unwrap();
        for path in paths {
            if all.len() < self.wanted && !all.contains(&path) {
                (self.on_solution.lock().unwrap())(&path);
                all.push(path);
                if self.user_stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                    self.check();
                    return;
                }
            }
        }
        if all.len() >= self.wanted {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Part of a sequence, from the end.
#[derive(Clone)]
struct Node {
    /// What it does to the solved puzzle.
    y: Cube,
    /// Of the sequence filter.
    state: usize,
    /// Its moves, last first.
    path: Vec<Move>,
}

struct Worker<'a, 's> {
    solver: &'a GoalSolver,
    shared: &'a Shared<'s>,
    path: Vec<Move>,
    nodes: u64,
    next_check: u64,
    stopped: bool,
}

impl Worker<'_, '_> {
    fn should_stop(&mut self) -> bool {
        if !self.stopped && self.nodes >= self.next_check {
            self.next_check = self.nodes + 4096;
            self.stopped = self.shared.check();
        }
        self.stopped
    }

    /// Every sequence of `left` more moves.
    fn search(&mut self, y: &Cube, left: u8, state: usize) {
        self.nodes += 1;
        if self.should_stop() {
            return;
        }
        let solver = self.solver;
        if left == 0 {
            self.report(y);
            return;
        }
        let at = y.bytes();
        let mut mask = solver.filter.mask(state);
        for b in &solver.bounds {
            let [r0, r1, r2] = b.rows(&solver.prepend, &at);
            let mut keep = 0;
            for i in bits(mask) {
                let d = b.table[index(r0[i], r1[i], r2[i])];
                keep |= u128::from(d < left) << i;
            }
            mask = keep;
            if mask == 0 {
                return;
            }
        }
        if let Some((near, keys)) = solver.near_keys()
            && left - 1 <= near.radius
        {
            self.nodes += u64::from(mask.count_ones());
            let mut keep = 0;
            for i in bits(mask) {
                let key = solver.child_key(keys, &at, i);
                keep |= u128::from(near.get(key).is_some_and(|d| d < left)) << i;
            }
            mask = keep;
        }
        for i in bits(mask) {
            let m = put_before(i);
            self.path.push(m);
            self.search(&m.cube().then(y), left - 1, solver.filter.next(state, i));
            self.path.pop();
            if self.stopped {
                return;
            }
        }
    }

    /// Records the sequence, if it leads to the goal and not before its end.
    fn report(&mut self, y: &Cube) {
        if matches!(self.solver.start, Start::Open(..)) {
            // Checking it can take as long as thousands of nodes.
            self.next_check = 0;
        }
        let found = self.solver.solutions(y, &self.path);
        if found.is_empty() {
            return;
        }
        self.shared.add(found);
        self.stopped = self.shared.stop.load(Ordering::Relaxed);
    }
}

/// A node of [`GoalSolver::improve`]: what its sequence does to the solved puzzle, which one
/// of the length before it comes from, and the index of the move put before that.
type Kept = (Cube, u32, u8);

/// Scores this and above are for nodes that can't help.
const HOPELESS: u16 = 1023;

impl GoalSolver {
    /// Makes the tables for getting from `cube` to `goal`, or `None` if it is clear that no
    /// state looks like the goal.
    pub fn new(cube: &Cube, goal: &Goal, threads: usize) -> Option<GoalSolver> {
        let state = Oracle::from_cube(cube);
        let back = goal.backward(&state);
        GoalSolver::with(Start::State(state), goal, back, threads)
    }

    /// Makes the tables for getting from any state that meets `from`, as it is held, to `to`.
    /// A sequence is a solution if it does that for at least one state.
    pub fn between(from: &Goal, to: &Goal, threads: usize) -> Option<GoalSolver> {
        if let Some(state) = from.stand_in(to) {
            let back = to.backward(&state);
            return GoalSolver::with(Start::State(state), to, back, threads);
        }
        GoalSolver::with(
            Start::Open(from.clone(), Box::new(from.towards(to))),
            to,
            to.backward_from(from),
            threads,
        )
    }

    fn with(start: Start, goal: &Goal, back: Backward, threads: usize) -> Option<GoalSolver> {
        let threads = threads.clamp(1, MOST_THREADS);
        // Nothing can look right at some position.
        if back.holds.is_empty() {
            return None;
        }
        let prepend = prepend();
        let wanted: Vec<usize> = (0..15).filter(|&p| back.is_wanted(p)).collect();
        let triples = triples(&wanted);
        let next = AtomicUsize::new(0);
        let bounds = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..threads.min(triples.len()) {
                s.spawn(|| {
                    while let Some(&at) = triples.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let bound = Bound::new(&back, at, &prepend);
                        bounds.lock().unwrap().push(bound);
                    }
                });
            }
        });
        let bounds: Option<Vec<Bound>> = bounds.into_inner().unwrap().into_iter().collect();
        let bounds = bounds?;
        let near = back.keys().map(|k| Near::new(&back.starts, k, threads));
        Some(GoalSolver {
            start,
            goal: goal.clone(),
            near,
            back,
            wanted,
            prepend,
            bounds,
            filter: SequenceFilter::all(),
        })
    }

    #[inline(always)]
    fn near_keys(&self) -> Option<(&Near, &Keys)> {
        self.near.as_ref().zip(self.back.keys())
    }

    /// The key wanted before the child `i` of the node at `y`.
    #[inline(always)]
    fn child_key(&self, keys: &Keys, y: &[u8; 16], i: usize) -> u64 {
        // The last position is wanted too, though it never changes.
        let last = keys.wanted_part(15, y[15]);
        self.wanted.iter().fold(last, |k, &p| {
            k.wrapping_add(keys.wanted_part(p, self.prepend[usize::from(y[p])][i]))
        })
    }

    fn bound(&self, y: &Cube) -> u8 {
        let y = y.bytes();
        let of = |b: &Bound| b.table[index(y[b.at[0]], y[b.at[1]], y[b.at[2]])];
        self.bounds.iter().map(of).max().unwrap_or(0)
    }

    /// The sequences of [`GoalSolver::new`]'s state that a node stands for, one for each way
    /// to hold the puzzle in which it looks right, without those that get there on the way.
    fn solutions(&self, y: &Cube, path: &[Move]) -> Vec<Vec<Move>> {
        let mut holds = self.back.holds_after(y);
        let mut out: Vec<Vec<Move>> = Vec::new();
        for (i, word) in holds.iter_mut().enumerate() {
            while *word != 0 {
                let hold = self.back.holds[64 * i + word.trailing_zeros() as usize];
                *word &= *word - 1;
                let twists = path
                    .iter()
                    .rev()
                    .map(|m| m.twist().conjugated(hold.inverse()));
                // Told by what it does to the pieces, whichever way it was held.
                let (moves, _) = to_moves(twists);
                if !out.contains(&moves) {
                    out.push(moves);
                }
            }
        }
        out.retain(|moves| {
            // Every position may look right by itself, but not all at once.
            let open = matches!(self.start, Start::Open(..));
            if open && !self.is_met_after(moves) {
                return false;
            }
            // It may look right on the way, held another way.
            if (1..moves.len()).any(|n| self.is_met_after(&moves[..n])) {
                return false;
            }
            assert!(
                open || self.is_met_after(moves),
                "goal solver produced a wrong solution"
            );
            true
        });
        out
    }

    /// Whether `moves` get to the goal.
    fn is_met_after(&self, moves: &[Move]) -> bool {
        let after = |mut state: Oracle| {
            for m in moves {
                state.twist(m.twist());
            }
            state
        };
        match &self.start {
            Start::State(state) => self.goal.is_met(&after(*state)),
            Start::Open(_, towards) => towards.start(&after(Oracle::SOLVED)).is_some(),
        }
    }

    /// Searches for the shortest sequences. The options and the result are those of
    /// [`crate::OptimalSolver`], with the goal in place of solved. Sequences that get there
    /// on the way are left out. If the goal is met from the start, the first is empty, and the
    /// others are ways to leave it and come back.
    pub fn solve(&self, options: &OptimalOptions) -> OptimalResult {
        self.solve_with_progress(options, None, &mut |_| {}, &mut |_| {})
    }

    /// Like [`GoalSolver::solve`], calling `on_solution` with each solution as it is found
    /// (in order of length), and `on_depth(d)` before searching length `d`, until one is
    /// found.
    ///
    /// If little is left open, its tables are no match for those of the optimal solver, which
    /// can search every way to fill it in instead. `optimal` is called for one when that is
    /// quicker.
    pub fn solve_with_progress(
        &self,
        options: &OptimalOptions,
        optimal: Option<Load<'_>>,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
        on_depth: &mut dyn FnMut(usize),
    ) -> OptimalResult {
        let start = Instant::now();
        let shared = Shared {
            stop: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
            deadline: options.time_limit.and_then(|d| start.checked_add(d)),
            user_stop: options.stop.as_ref().map(Stop::flag),
            wanted: options.max_solutions.max(1),
            found: Mutex::new(Vec::new()),
            on_solution: Mutex::new(on_solution),
        };
        let max_length = options.max_length.unwrap_or(MAX_LENGTH).min(MAX_LENGTH);
        let first = usize::from(self.bound(&Cube::SOLVED));
        let mut lower = first;
        let mut nodes = 0;
        let threads = options.threads.clamp(1, MOST_THREADS);
        let mut each = Each {
            optimal,
            solver: None,
            ways: None,
            nodes: 0.0,
        };
        for d in first..=max_length {
            if shared.check() {
                break;
            }
            let none = shared.found.lock().unwrap().is_empty();
            if none {
                lower = d;
                on_depth(d);
            }
            nodes += match each.quicker(self, d) {
                Some((solver, ways)) => {
                    let nodes = self.each(solver, ways, d, threads, &shared);
                    // Had it been searched the other way.
                    each.nodes *= GROWTH;
                    nodes
                }
                None => {
                    let nodes = self.iteration(d, threads, &shared);
                    each.nodes = nodes as f64 * GROWTH;
                    nodes
                }
            };
            if shared.stop.load(Ordering::Relaxed) {
                break;
            }
            // If any one move does it, every longer sequence was there on the way.
            let all = d == 1 && Move::all().all(|m| self.is_met_after(&[m]));
            if all {
                break;
            }
            if none && shared.found.lock().unwrap().is_empty() {
                lower = d + 1;
            }
        }
        let solutions = shared.found.into_inner().unwrap();
        OptimalResult {
            lower_bound: solutions.first().map_or(lower, Vec::len),
            solutions,
            finished: !shared.timed_out.load(Ordering::Relaxed),
            nodes,
            elapsed: start.elapsed(),
        }
    }

    /// Every sequence of exactly `d` moves, split over threads by the last moves.
    fn iteration(&self, d: usize, threads: usize, shared: &Shared<'_>) -> u64 {
        let depth = d.min(2);
        let left = (d - depth) as u8;
        let mut roots = vec![Node {
            y: Cube::SOLVED,
            state: self.filter.start(),
            path: Vec::new(),
        }];
        for k in 0..depth {
            let left = (d - k - 1) as u8;
            let mut next = Vec::new();
            for n in &roots {
                for i in bits(self.filter.mask(n.state)) {
                    let m = put_before(i);
                    let y = m.cube().then(&n.y);
                    if self.bound(&y) <= left {
                        let mut path = n.path.clone();
                        path.push(m);
                        next.push(Node {
                            y,
                            state: self.filter.next(n.state, i),
                            path,
                        });
                    }
                }
            }
            roots = next;
        }
        let next = AtomicUsize::new(0);
        let nodes = AtomicU64::new(0);
        std::thread::scope(|s| {
            for _ in 0..threads.min(roots.len()) {
                s.spawn(|| {
                    let _guard = StopOnPanic(&shared.stop);
                    let mut w = Worker {
                        solver: self,
                        shared,
                        path: Vec::new(),
                        nodes: 0,
                        next_check: 0,
                        stopped: false,
                    };
                    while let Some(n) = roots.get(next.fetch_add(1, Ordering::Relaxed)) {
                        w.path.clone_from(&n.path);
                        w.search(&n.y, left, n.state);
                        if w.stopped {
                            break;
                        }
                    }
                    nodes.fetch_add(w.nodes, Ordering::Relaxed);
                });
            }
        });
        nodes.into_inner()
    }

    /// Every way to fill in what is open, as a state to solve, and how the start is held.
    /// `None` if there are more than `most`.
    fn ways(&self, most: usize) -> Option<Vec<(Cube, SignedPerm)>> {
        let starts = match &self.start {
            Start::State(state) => vec![*state],
            Start::Open(from, _) => from.fillings().all(most)?,
        };
        let ends = self.goal.fillings().all(most)?;
        // The same ones held another way are no others.
        let ends: HashSet<Cube> = ends.iter().map(|end| end.to_cube().inverse()).collect();
        if starts.len().saturating_mul(ends.len()) > most {
            return None;
        }
        let way = |from: &Oracle, end: &Cube| (end.then(&from.to_cube()), from.pieces[15]);
        let mut ways: Vec<_> = starts
            .iter()
            .flat_map(|from| ends.iter().map(move |end| way(from, end)))
            .collect();
        let mut seen = HashSet::new();
        ways.retain(|way| seen.insert(*way));
        Some(ways)
    }

    /// Every sequence of exactly `d` moves, by those that solve each of `ways`.
    fn each(
        &self,
        solver: &OptimalSolver,
        ways: &[(Cube, SignedPerm)],
        d: usize,
        threads: usize,
        shared: &Shared<'_>,
    ) -> u64 {
        let mut nodes = 0;
        for (rest, held) in ways {
            if shared.check() {
                break;
            }
            let stops = [Some(&shared.stop), shared.user_stop];
            nodes += solver.of_length(rest, d, threads, shared.deadline, stops, &mut |path| {
                let (path, _) = to_moves(path.iter().map(|m| m.twist().conjugated(*held)));
                if !(1..path.len()).any(|n| self.is_met_after(&path[..n])) {
                    assert!(
                        self.is_met_after(&path),
                        "goal solver produced a wrong solution"
                    );
                    shared.add(vec![path]);
                }
            });
        }
        // The last one may have been cut short.
        shared.check();
        nodes
    }

    /// Looks for ever shorter sequences of at most `max_length` moves until `stop` is set or
    /// the time is up, calling `on_solution` with each one shorter than those before.
    /// Without `fast`, it may find none if the goal is far. Returns whether it ended by itself
    /// instead, with nothing more to try; it always does if there is no `stop` or time limit.
    pub fn improve(
        &self,
        fast: Option<&FastSolver>,
        threads: usize,
        max_length: Option<usize>,
        time_limit: Option<Duration>,
        stop: Option<&Stop>,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
    ) -> bool {
        let deadline = time_limit.and_then(|d| Instant::now().checked_add(d));
        let stopped =
            || deadline.is_some_and(|d| Instant::now() >= d) || stop.is_some_and(Stop::is_stopped);
        let threads = threads.clamp(1, MOST_THREADS);
        let best = max_length.unwrap_or(MAX_LENGTH).min(MAX_LENGTH) + 1;
        if let Some(path) = self.solutions(&Cube::SOLVED, &[]).first() {
            on_solution(path);
            return true;
        }
        // Wider ones would take gigabytes.
        let widths = [10, 12, 14, 16, 18, 20].map(|k| Some(1 << k));
        let search = Fill {
            solver: self,
            ends: self.goal.fillings(),
            starts: match &self.start {
                Start::State(_) => None,
                Start::Open(from, _) => Some(from.fillings()),
            },
            threads,
            deadline,
            stop,
            best: AtomicUsize::new(best),
            tried: Mutex::default(),
            on_solution: Mutex::new(on_solution),
        };
        let best = || search.best.load(Ordering::Relaxed);
        // Only the caller can end the last round.
        let last = (deadline.is_some() || stop.is_some()).then_some(None);
        for width in widths.into_iter().chain(last) {
            let start = Instant::now();
            if let Some(width) = width
                && let Some(path) = self.beam(width, threads, best(), &stopped)
            {
                search.report(&path);
            }
            // As long again for the other way, while it may do better, and in the end as long
            // as there is.
            let until = width.map(|_| Instant::now() + start.elapsed().max(FILL_TIME));
            if let Some(fast) = fast {
                search.run(fast, until);
            }
            if stopped() {
                return false;
            }
        }
        true
    }

    /// Goes on from the `width` best nodes of each length, for a sequence shorter than
    /// `best`.
    fn beam(
        &self,
        width: usize,
        threads: usize,
        best: usize,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Option<Vec<Move>> {
        let mut levels: Vec<Vec<Kept>> = vec![vec![(Cube::SOLVED, 0, 0)]];
        for g in 1..best {
            if stopped() {
                return None;
            }
            let level = &levels[g - 1];
            let part = level.len().div_ceil(threads);
            let scored: Vec<Scored> = std::thread::scope(|s| {
                let handles: Vec<_> = level
                    .chunks(part)
                    .map(|nodes| s.spawn(move || self.score(nodes, g, best, stopped)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("goal worker panicked"))
                    .collect()
            });
            if stopped() {
                return None;
            }
            let mut ends: Vec<(u8, usize)> = scored
                .iter()
                .enumerate()
                .flat_map(|(k, s)| {
                    s.ends
                        .iter()
                        .map(move |&(d, i)| (d, i + k * part * N_MOVES))
                })
                .collect();
            ends.sort_unstable();
            for (n, (d, i)) in ends.into_iter().enumerate() {
                let slow = matches!(self.start, Start::Open(..));
                if (slow || n % 4096 == 4095) && stopped() {
                    return None;
                }
                // From the first move so far to the last one.
                let mut path = vec![put_before(i % N_MOVES)];
                let mut parent = i / N_MOVES;
                let y = path[0].cube().then(&level[parent].0);
                for level in levels[1..].iter().rev() {
                    let (_, before, i) = level[parent];
                    path.push(put_before(usize::from(i)));
                    parent = before as usize;
                }
                path.reverse();
                if let Some(path) = self.finish(&y, d, &mut path) {
                    return Some(path);
                }
            }
            // The scores to keep, best first.
            let mut cut = 0;
            let mut n = 0;
            while cut < HOPELESS && n < width * 2 {
                n += scored
                    .iter()
                    .map(|s| s.counts[usize::from(cut)] as usize)
                    .sum::<usize>();
                cut += 1;
            }
            // Of those with the worst score kept there can be any number.
            let mut excess = n.saturating_sub(width * 2);
            let mut order: Vec<(u16, u32)> = Vec::with_capacity(n - excess);
            for (k, s) in scored.iter().enumerate().rev() {
                for (i, &x) in s.scores.iter().enumerate().rev() {
                    if x + 1 == cut && excess > 0 {
                        excess -= 1;
                    } else if x < cut {
                        order.push((x, (i + k * part * N_MOVES) as u32));
                    }
                }
            }
            order.sort_unstable();
            let mut seen = HashSet::new();
            let mut next = Vec::new();
            for (_, i) in order {
                let (parent, i) = (i as usize / N_MOVES, i as usize % N_MOVES);
                let y = put_before(i).cube().then(&level[parent].0);
                if seen.insert(self.same(&y)) {
                    next.push((y, parent as u32, i as u8));
                    if next.len() == width {
                        break;
                    }
                }
            }
            if next.is_empty() {
                return None;
            }
            levels.push(next);
        }
        None
    }

    /// The same for nodes that are as good as each other.
    fn same(&self, y: &Cube) -> u128 {
        match self.back.keys() {
            Some(keys) => keys.wanted_before(y).into(),
            None => {
                let y = y.bytes();
                let wanted = self.wanted.iter();
                wanted.fold(0, |k, &p| k | u128::from(y[p]) << (8 * p))
            }
        }
    }

    /// Scores the children of `nodes`, sequences of `g` moves: the lower the closer to the
    /// goal they seem.
    fn score(
        &self,
        nodes: &[Kept],
        g: usize,
        best: usize,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Scored {
        let mut out = Scored {
            scores: Vec::with_capacity(nodes.len() * N_MOVES),
            counts: vec![0; usize::from(HOPELESS) + 1],
            ends: Vec::new(),
        };
        let near = self.near_keys();
        for (n, (y, _, _)) in nodes.iter().enumerate() {
            if n % 4096 == 4095 && stopped() {
                break;
            }
            let at = y.bytes();
            let mut sums = [0u16; N_MOVES];
            let mut bounds = [0u8; N_MOVES];
            for b in &self.bounds {
                let [r0, r1, r2] = b.rows(&self.prepend, &at);
                for i in 0..N_MOVES {
                    let d = b.table[index(r0[i], r1[i], r2[i])];
                    sums[i] += u16::from(d);
                    bounds[i] = bounds[i].max(d);
                }
            }
            for i in 0..N_MOVES {
                let mut bound = bounds[i];
                match near {
                    Some((near, keys)) if bound <= near.radius => {
                        let d = near.get(self.child_key(keys, &at, i));
                        if let Some(d) = d.filter(|&d| g + usize::from(d) < best) {
                            out.ends.push((d, out.scores.len() + i));
                        }
                        bound = near.radius + 1;
                    }
                    None if bound == 0 => out.ends.push((0, out.scores.len() + i)),
                    _ => {}
                }
                if g + usize::from(bound) >= best {
                    sums[i] = HOPELESS;
                }
                out.counts[usize::from(sums[i])] += 1;
            }
            out.scores.extend(sums);
        }
        out
    }

    /// Completes a node with `d` moves before it, if it can be. `path` has its moves, last
    /// first.
    fn finish(&self, y: &Cube, d: u8, path: &mut Vec<Move>) -> Option<Vec<Move>> {
        if d == 0 {
            return self.solutions(y, path).into_iter().next();
        }
        let (near, keys) = self.near_keys()?;
        let at = y.bytes();
        for i in 0..N_MOVES {
            if near.get(self.child_key(keys, &at, i)) == Some(d - 1) {
                let m = put_before(i);
                path.push(m);
                if let Some(found) = self.finish(&m.cube().then(y), d - 1, path) {
                    return Some(found);
                }
                path.pop();
            }
        }
        None
    }
}

/// Gives the optimal solver, if there is one to use.
type Load<'a> = &'a dyn Fn() -> Option<Arc<OptimalSolver>>;

/// Tells when it is quicker to search every way to fill in what is open by itself.
struct Each<'a> {
    /// `None` when it can't be.
    optimal: Option<Load<'a>>,
    solver: Option<Arc<OptimalSolver>>,
    ways: Option<Vec<(Cube, SignedPerm)>>,
    /// About how many nodes the next length takes otherwise.
    nodes: f64,
}

impl Each<'_> {
    /// The solver and the ways to search, if that is quicker for length `d`.
    fn quicker(
        &mut self,
        goal: &GoalSolver,
        d: usize,
    ) -> Option<(&OptimalSolver, &[(Cube, SignedPerm)])> {
        let load = self.optimal.filter(|_| self.nodes >= QUICK)?;
        if self.ways.is_none() {
            self.ways = goal.ways(MOST_WAYS);
        }
        let Some(ways) = &self.ways else {
            self.optimal = None;
            return None;
        };
        let quicker = |table: u8| {
            let nodes = OptimalSolver::cost(table, d) * ways.len() as f64;
            nodes < self.nodes * OPTIMAL_SPEED
        };
        if self.solver.is_none() && quicker(DistanceTable::Large.radius()) {
            self.solver = load();
            if self.solver.is_none() {
                self.optimal = None;
            }
        }
        let solver = self.solver.as_deref()?;
        quicker(solver.tables().cells.radius()).then_some((solver, ways))
    }
}

/// What [`GoalSolver::improve`] has found, and its search of states that look like the goal,
/// filled in at random.
struct Fill<'a> {
    solver: &'a GoalSolver,
    ends: Fillings,
    /// If the start is open too.
    starts: Option<Fillings>,
    threads: usize,
    deadline: Option<Instant>,
    stop: Option<&'a Stop>,
    /// The length to beat.
    best: AtomicUsize,
    /// The rounds of the two-phase search done for the way between two states.
    tried: Mutex<HashMap<Cube, usize>>,
    #[allow(clippy::type_complexity)]
    on_solution: Mutex<&'a mut (dyn FnMut(&[Move]) + Send)>,
}

impl Fill<'_> {
    /// Tries states until `until`, or while they may give something shorter.
    fn run(&self, fast: &FastSolver, until: Option<Instant>) {
        let useless = || self.best.load(Ordering::Relaxed) <= FILL_ABOVE;
        let stopped = || {
            self.stop.is_some_and(Stop::is_stopped)
                || self.deadline.is_some_and(|d| Instant::now() >= d)
        };
        if useless() || stopped() {
            return;
        }
        let mut rng = rand::rng();
        // Few states are worth all the time there is, and without its table, the quick search
        // finds nothing. Otherwise, only a first solution comes from here.
        let few = self.solver.ways(FEW);
        let more = few.as_ref().map_or(Duration::ZERO, |_| FEW_TIME);
        let until = until.map(|u| u + more);
        let until = match (until, self.deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        // Set when there is nothing left to try, or by a panic.
        let over = AtomicBool::new(false);
        let done = || {
            useless()
                || stopped()
                || until.is_some_and(|u| Instant::now() >= u)
                || over.load(Ordering::Relaxed)
        };
        let solve = |rest: &Cube, held, time: Option<Duration>| {
            let left = until.map(|u| u.saturating_duration_since(Instant::now()));
            let options = FastOptions {
                threads: self.threads,
                max_length: Some(self.best.load(Ordering::Relaxed) - 1),
                time_limit: match (time, left) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                },
                stop: self.stop.cloned(),
                ..FastOptions::default()
            };
            let r = fast.solve(rest, &options);
            if let Some(path) = r.solution {
                self.found(&path, held);
            }
            r.exhausted
        };
        if let Some(mut few) = few {
            // As long for each, and if there is no end to it, twice as long every time.
            let mut time = match until {
                Some(u) => u.saturating_duration_since(Instant::now()) / few.len().max(1) as u32,
                None => FEW_TIME,
            };
            while !done() && !few.is_empty() {
                let one = few.len() == 1;
                // Until nothing shorter is left to find for it.
                few.retain(|(rest, held)| done() || !solve(rest, *held, (!one).then_some(time)));
                time = time.saturating_mul(2);
            }
            return;
        }
        let mut first = self.best.load(Ordering::Relaxed) == MAX_LENGTH + 1;
        while (first || !fast.has_two_phase()) && !done() {
            first = false;
            let Some((rest, held)) = self.random(&mut rng) else {
                return;
            };
            solve(&rest, held, Some(FILL_TIME));
        }
        if done() {
            return;
        }
        std::thread::scope(|s| {
            for _ in 0..self.threads {
                s.spawn(|| {
                    let _guard = StopOnPanic(&over);
                    let mut rng = rand::rng();
                    // States in a row that have been searched in full.
                    let mut exhausted = 0;
                    while !done() {
                        let Some((rest, held)) = self.random(&mut rng) else {
                            return;
                        };
                        let best = self.best.load(Ordering::Relaxed);
                        let rounds = self.rounds(rest, best);
                        if rounds.is_empty() {
                            exhausted += 1;
                            if exhausted == ALL_TRIED {
                                over.store(true, Ordering::Relaxed);
                            }
                            continue;
                        }
                        exhausted = 0;
                        if let Some(path) = fast.solve_rounds(&rest, best, rounds, until, self.stop)
                        {
                            self.found(&path, held);
                        }
                    }
                });
            }
        });
    }

    /// The way from a start to an end, as a state to solve, and how the start is held.
    fn random(&self, rng: &mut ThreadRng) -> Option<(Cube, SignedPerm)> {
        let from = match &self.solver.start {
            Start::State(state) => *state,
            Start::Open(..) => self.starts.as_ref()?.random(rng)?,
        };
        let end = self.ends.random(rng)?;
        Some((
            end.to_cube().inverse().then(&from.to_cube()),
            from.pieces[15],
        ))
    }

    /// What to search next for a state: at first what is quickest to give something shorter,
    /// and more each time it comes up again, as it does if there are few.
    fn rounds(&self, rest: Cube, best: usize) -> Range<usize> {
        let mut tried = self.tried.lock().unwrap();
        if tried.len() >= MOST_TRIED {
            tried.clear();
        }
        match tried.entry(rest) {
            Entry::Vacant(e) => {
                e.insert(0);
                // Ends are hardly ever nearer than the radius of their table.
                let quick = &ROUNDS[..QUICK_ROUNDS];
                let longer = |r: &(usize, usize)| r.0 + RADIUS >= best;
                let i = quick.iter().position(longer).unwrap_or(QUICK_ROUNDS);
                i.max(1) - 1..i.max(1)
            }
            Entry::Occupied(mut e) => {
                let from = *e.get();
                let to = (from + 1).clamp(QUICK_ROUNDS, ROUNDS.len());
                e.insert(to);
                from..to
            }
        }
    }

    /// Reports a solution of what [`Fill::random`] gave, up to where it gets to the goal.
    fn found(&self, path: &[Move], held: SignedPerm) {
        let (path, _) = to_moves(path.iter().map(|m| m.twist().conjugated(held)));
        let n = (0..=path.len()).find(|&n| self.solver.is_met_after(&path[..n]));
        self.report(&path[..n.expect("goal solver produced a wrong solution")]);
    }

    fn report(&self, path: &[Move]) {
        let mut on_solution = self.on_solution.lock().unwrap();
        if path.len() < self.best.load(Ordering::Relaxed) {
            self.best.store(path.len(), Ordering::Relaxed);
            on_solution(path);
        }
    }
}

/// The children of some nodes of [`GoalSolver::improve`].
struct Scored {
    /// [`N_MOVES`] for each node.
    scores: Vec<u16>,
    /// How many have each score.
    counts: Vec<u32>,
    /// Those that seem to be near the start, by distance.
    ends: Vec<(u8, usize)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimal::OptimalTables;
    use hypersolve_core::Face;
    use hypersolve_core::stickers::Painting;
    use hypersolve_tables::cell_filter::CellFilter;
    use hypersolve_tables::class_ball::ClassBall;
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    use std::collections::HashMap;

    fn scramble(rng: &mut StdRng, c: Cube, n: usize) -> Cube {
        c.apply_all((0..n).map(|_| Move::new(rng.random_range(0..92)).unwrap()))
    }

    /// Some of the stickers of `cube`, held some way: by themselves, whole pieces or whole
    /// colors.
    fn goal(rng: &mut StdRng, cube: &Cube, kind: usize, keep: f64) -> Goal {
        let mut o = Oracle::from_cube(cube);
        o.rotate(SignedPerm::rotations()[rng.random_range(0..192)]);
        let colors = o.stickers();
        let pieces: [bool; 16] = std::array::from_fn(|_| rng.random_bool(keep));
        let faces: [bool; 8] = std::array::from_fn(|_| rng.random_bool(keep));
        let painting: Painting = std::array::from_fn(|i| {
            let on = match kind {
                0 => rng.random_bool(keep),
                1 => pieces[i / 4],
                _ => faces[colors[i] as usize],
            };
            on.then_some(colors[i])
        });
        Goal::painted(&painting)
    }

    fn end(cube: &Cube, path: &[Move]) -> Cube {
        cube.apply_all(path.iter().copied())
    }

    /// Those of `states` that look like the goal.
    fn looks_right(goal: &Goal, states: &[Cube]) -> HashSet<Cube> {
        std::thread::scope(|s| {
            let right = |c: &&Cube| goal.is_met(&Oracle::from_cube(c));
            let parts: Vec<_> = states
                .chunks(states.len().div_ceil(16))
                .map(|part| s.spawn(move || part.iter().filter(right).copied().collect()))
                .collect();
            let parts = parts.into_iter().map(|p| p.join().unwrap());
            parts.flat_map(|p: Vec<Cube>| p).collect()
        })
    }

    /// Finds exactly the closest states that look like the goal, going through every state
    /// around.
    #[test]
    fn finds_the_closest_states() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut seen = [0; 4];
        let mut with_keys = 0;
        for i in 0..36 {
            let start = Cube::random(&mut rng);
            let keep = rng.random_range(0.1..0.8);
            // Three moves away takes a while to go through.
            let near = scramble(&mut rng, start, if i % 12 == 11 { 3 } else { i % 3 });
            let goal = goal(&mut rng, &near, i / 3 % 3, keep);
            let mut layer = vec![start];
            let mut all = HashSet::from([start]);
            let mut d = 0;
            let expected = loop {
                let right = looks_right(&goal, &layer);
                if !right.is_empty() {
                    break right;
                }
                d += 1;
                layer = layer
                    .iter()
                    .flat_map(|c| Move::all().map(|m| c.apply(m)))
                    .filter(|c| all.insert(*c))
                    .collect();
            };
            seen[d] += 1;
            let solver = GoalSolver::new(&start, &goal, 8).unwrap();
            with_keys += u32::from(solver.near.is_some());
            let r = solver.solve(&OptimalOptions {
                max_solutions: usize::MAX,
                max_length: Some(d),
                ..OptimalOptions::default()
            });
            assert!(r.finished);
            assert_eq!(r.lower_bound, d);
            let ends: HashSet<Cube> = r.solutions.iter().map(|p| end(&start, p)).collect();
            assert_eq!(ends, expected, "distance {d}");
            // The other search is only sure to end up somewhere right.
            let stop = Stop::new();
            let mut last = usize::MAX;
            solver.improve(None, 8, None, None, Some(&stop), &mut |p| {
                assert!(p.len() < last && p.len() >= d);
                let end = Oracle::from_cube(&end(&start, p));
                assert!(goal.is_met(&end));
                last = p.len();
                stop.stop();
            });
            assert_ne!(last, usize::MAX);
        }
        assert!(seen.iter().all(|&n| n >= 2), "{seen:?}");
        assert!((8..30).contains(&with_keys), "{with_keys}");
    }

    /// Longer sequences than the shortest are listed too, unless they get there earlier.
    #[test]
    fn lists_what_does_not_get_there_earlier() {
        let mut products: HashMap<Cube, u32> = HashMap::new();
        for a in Move::all() {
            *products.entry(*a.cube()).or_default() += 1;
            for b in Move::all() {
                *products.entry(a.cube().apply(b)).or_default() += 1;
            }
        }
        // Two sets of colors that fit held several ways, and a few at random.
        let mut rng = StdRng::seed_from_u64(3);
        let mut goals = vec![[u8::MAX; 64]; 5];
        let set = |f: &[Face]| f.iter().fold(0, |c, &f| c | 1 << f as u8);
        goals[0][60] = set(&[Face::L, Face::D]);
        goals[0][4] = set(&[Face::R, Face::U, Face::O]);
        goals[0][1] = set(&[Face::L, Face::R, Face::U]);
        goals[0][2] = set(&[Face::B, Face::R, Face::L]);
        for goal in &mut goals[1..4] {
            for _ in 0..5 {
                goal[rng.random_range(0..64)] = rng.random_range(1..255);
            }
        }
        // One cell's pieces, which look right already.
        let solved = Oracle::SOLVED.stickers();
        for (i, colors) in goals[1].iter_mut().enumerate() {
            *colors = if i < 32 {
                1 << solved[i] as u8
            } else {
                u8::MAX
            };
        }
        let mut earlier = 0;
        let mut any_does = false;
        for goal in goals.into_iter().map(Goal::new) {
            let start = Cube::SOLVED;
            let Some(solver) = GoalSolver::new(&start, &goal, 8) else {
                continue;
            };
            let got = solver.solve(&OptimalOptions {
                max_solutions: usize::MAX,
                max_length: Some(2),
                ..OptimalOptions::default()
            });
            assert!(got.finished);
            let met = |path: &[Move]| goal.is_met(&Oracle::from_cube(&end(&start, path)));
            let first: Vec<bool> = Move::all().map(|a| met(&[a])).collect();
            let mut expected = HashSet::new();
            if met(&[]) {
                expected.insert(Vec::new());
                assert_eq!(got.solutions[0], []);
            }
            if first.iter().all(|&x| x) {
                assert_eq!(got.solutions.len(), 1 + N_MOVES);
                any_does = true;
                continue;
            }
            for a in Move::all() {
                let one = first[a.index()];
                if one {
                    expected.insert(vec![a]);
                }
                for b in Move::all().filter(|&b| met(&[a, b])) {
                    if one {
                        earlier += 1;
                    } else {
                        expected.insert(vec![a, b]);
                    }
                }
            }
            // Of sequences that do the same only one is listed.
            let alone = |p: &&Vec<Move>| products[&end(&Cube::SOLVED, p)] == 1;
            let got: HashSet<Vec<Move>> = got.solutions.into_iter().collect();
            assert!(got.is_subset(&expected));
            assert!(expected.iter().filter(alone).all(|p| got.contains(p)));
        }
        assert!(earlier > 0 && any_does);
    }

    /// From a goal to another: the same as going through every sequence, and as what is found
    /// from each state if one of them is.
    #[test]
    fn finds_the_closest_between_goals() {
        let mut rng = StdRng::seed_from_u64(5);
        let mut seen = [0; 3];
        let mut open = 0;
        for i in 0..24 {
            let state = Cube::random(&mut rng);
            let near = scramble(&mut rng, state, i % 3);
            let keep = rng.random_range(0.2..0.9);
            let from = if i % 4 == 0 {
                // All that the second is about, and more.
                goal(&mut rng, &state, 0, 0.95)
            } else {
                goal(&mut rng, &state, i / 3 % 3, keep)
            };
            let to = goal(&mut rng, &near, i / 9 % 3, keep);
            let towards = from.towards(&to);
            let leads = |path: &[Move]| {
                let mut moved = Oracle::SOLVED;
                for m in path {
                    moved.twist(m.twist());
                }
                let found = towards.start(&moved);
                if let Some((start, r)) = found {
                    assert!(from.shows(&start));
                    let mut end = start;
                    for m in path {
                        end.twist(m.twist());
                    }
                    end.rotate(r);
                    assert!(to.shows(&end));
                }
                found.is_some()
            };
            let mut paths = vec![vec![]];
            let mut d = 0;
            let expected: Vec<Vec<Move>> = loop {
                let right: Vec<_> = paths.iter().filter(|p| leads(p)).cloned().collect();
                if !right.is_empty() {
                    break right;
                }
                d += 1;
                let longer = paths.iter().flat_map(|p| {
                    Move::all().map(move |m| p.iter().copied().chain([m]).collect::<Vec<_>>())
                });
                paths = longer.collect();
            };
            assert!(d <= i % 3, "the scramble does it");
            seen[d] += 1;
            let ends = |paths: &[Vec<Move>]| -> HashSet<Cube> {
                paths.iter().map(|p| end(&Cube::SOLVED, p)).collect()
            };
            let solver = GoalSolver::between(&from, &to, 8).unwrap();
            open += u32::from(matches!(solver.start, Start::Open(..)));
            let r = solver.solve(&OptimalOptions {
                max_solutions: usize::MAX,
                max_length: Some(d),
                ..OptimalOptions::default()
            });
            assert!(r.finished);
            assert_eq!(r.lower_bound, d);
            assert_eq!(ends(&r.solutions), ends(&expected));
            let stop = Stop::new();
            let mut found = false;
            solver.improve(None, 8, None, None, Some(&stop), &mut |p| {
                assert!(leads(p));
                found = true;
                stop.stop();
            });
            assert!(found);
        }
        assert!(seen.iter().all(|&n| n >= 2), "{seen:?}");
        assert!((8..22).contains(&open), "{open}");
    }

    /// Searching every way to fill in what is open finds what searching for the goal does.
    #[test]
    fn each_way_by_itself_finds_the_same() {
        let optimal = OptimalSolver::new(OptimalTables {
            ball: ClassBall::build(1, 8),
            cells: CellFilter::build(2, 1 << 20, 8),
        });
        let mut rng = StdRng::seed_from_u64(4);
        let (mut found, mut open) = (0, 0);
        for i in 0..12 {
            let a = Cube::random(&mut rng);
            let b = scramble(&mut rng, a, 3);
            let mut painted = |c: &Cube, open: usize| {
                let mut painting = Oracle::from_cube(c).stickers().map(Some);
                for p in rand::seq::index::sample(&mut rng, 16, open) {
                    painting[4 * p..4 * p + 4].fill(None);
                }
                Goal::painted(&painting)
            };
            let solver = match i % 3 {
                0 => GoalSolver::new(&a, &painted(&b, 2), 8),
                1 => GoalSolver::between(&painted(&a, 2), &painted(&b, 0), 8),
                _ => GoalSolver::between(&painted(&a, 1), &painted(&b, 2), 8),
            };
            let solver = solver.unwrap();
            open += u32::from(matches!(solver.start, Start::Open(..)));
            let ways = solver.ways(MOST_WAYS).unwrap();
            let mut shorter = HashSet::new();
            for d in 1..=4 {
                let search = |each: bool| -> HashSet<Cube> {
                    let mut ignore = |_: &[Move]| {};
                    let shared = Shared {
                        stop: AtomicBool::new(false),
                        timed_out: AtomicBool::new(false),
                        deadline: None,
                        user_stop: None,
                        wanted: usize::MAX,
                        found: Mutex::new(Vec::new()),
                        on_solution: Mutex::new(&mut ignore),
                    };
                    match each {
                        true => solver.each(&optimal, &ways, d, 8, &shared),
                        false => solver.iteration(d, 8, &shared),
                    };
                    let paths = shared.found.into_inner().unwrap();
                    assert!(paths.iter().all(|p| p.len() == d));
                    paths.iter().map(|p| end(&Cube::SOLVED, p)).collect()
                };
                // Either may leave out longer ways to do the same.
                let new = |mut ends: HashSet<Cube>| {
                    ends.retain(|e| !shorter.contains(e));
                    ends
                };
                let ends = new(search(true));
                assert_eq!(ends, new(search(false)), "case {i}, length {d}");
                found += ends.len();
                shorter.extend(ends);
            }
        }
        assert!(found >= 12 && open >= 6, "{found}, {open}");
    }

    /// Farther away, the search with the table around the start agrees with the one
    /// without.
    #[test]
    fn the_table_around_the_start_changes_nothing() {
        let mut rng = StdRng::seed_from_u64(2);
        let solved = Oracle::SOLVED.stickers();
        for (n, faces) in [
            (4, vec![]),
            (6, vec![]),
            (0, vec![Face::O]),
            (0, vec![Face::R]),
        ] {
            let painting = std::array::from_fn(|i| {
                (i / 4 < n || faces.contains(&solved[i])).then_some(solved[i])
            });
            let c = Cube::random(&mut rng);
            let mut solver = GoalSolver::new(&c, &Goal::painted(&painting), 8).unwrap();
            let options = |length| OptimalOptions {
                max_solutions: usize::MAX,
                max_length: Some(length),
                ..OptimalOptions::default()
            };
            let d = solver.solve(&OptimalOptions::default()).lower_bound;
            assert!(d >= 4, "{d}");
            let with = solver.solve(&options(d));
            assert!(solver.near.take().is_some());
            let without = solver.solve(&options(d));
            let set = |r: &OptimalResult| r.solutions.iter().cloned().collect::<HashSet<_>>();
            assert_eq!(set(&with), set(&without));
            assert!(!with.solutions.is_empty());
        }
    }

    /// The same piece in two places.
    #[test]
    fn what_cannot_be_has_no_solver() {
        let solved = Oracle::SOLVED.stickers();
        let mut painting: Painting = [None; 64];
        for i in 0..4 {
            painting[i] = Some(solved[i]);
        }
        // The opposite position has its stickers on the same axes.
        for i in 0..4 {
            painting[4 * 15 + i] = Some(solved[i]);
        }
        let goal = Goal::painted(&painting);
        assert!(GoalSolver::new(&Cube::SOLVED, &goal, 4).is_none());
    }

    /// Far away, by filling in what is open.
    #[test]
    #[ignore = "needs the tables of the fast solver"]
    fn fills_in_what_is_open() {
        let store = hypersolve_tables::store::TableStore::default();
        let fast = FastSolver::new(crate::FastTables::load(&store, Default::default()));
        let mut rng = StdRng::seed_from_u64(6);
        for (n, open) in [(12, false), (12, true), (15, false)] {
            let held = |rng: &mut StdRng, state: &Cube, n: usize| {
                let mut o = Oracle::from_cube(state);
                o.rotate(SignedPerm::rotations()[rng.random_range(0..192)]);
                let colors = o.stickers();
                Goal::painted(&std::array::from_fn(|i| (i / 4 < n).then_some(colors[i])))
            };
            let start = Cube::random(&mut rng);
            let to = held(&mut rng, &Cube::SOLVED, n);
            let from = held(&mut rng, &start, 13);
            let solver = match open {
                true => GoalSolver::between(&from, &to, 8),
                false => GoalSolver::new(&start, &to, 8),
            }
            .unwrap();
            assert_eq!(matches!(solver.start, Start::Open(..)), open);
            let towards = from.towards(&to);
            let stop = Stop::new();
            let mut last = usize::MAX;
            let limit = Some(Duration::from_secs(20));
            solver.improve(Some(&fast), 8, None, limit, Some(&stop), &mut |p| {
                let mut moved = Oracle::SOLVED;
                for m in p {
                    moved.twist(m.twist());
                }
                assert!(match open {
                    true => towards.start(&moved).is_some(),
                    false => to.is_met(&Oracle::from_cube(&end(&start, p))),
                });
                assert!(p.len() < last);
                last = p.len();
                if last <= 19 {
                    stop.stop();
                }
            });
            assert!(last <= 19, "{last}");
        }
    }

    /// With everything painted, it is the usual problem.
    #[test]
    fn a_whole_painting_is_one_state() {
        let mut rng = StdRng::seed_from_u64(3);
        for n in 0..6 {
            let c = scramble(&mut rng, Cube::SOLVED, n);
            let goal = goal(&mut rng, &Cube::SOLVED, 0, 1.0);
            let solver = GoalSolver::new(&c, &goal, 8).unwrap();
            let r = solver.solve(&OptimalOptions::default());
            assert!(r.solutions[0].len() <= n);
            assert!(end(&c, &r.solutions[0]).is_solved());
        }
    }
}
