//! One length after another, for the shortest sequences and lower bounds.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hypersolve_core::moves::to_moves;
use hypersolve_core::{Cube, Move, SignedPerm};

use super::tables::{bits, index, put_before};
use super::{GoalSolver, MAX_LENGTH, MOST_THREADS, Start};
use crate::optimal::{DistanceTable, OptimalOptions, OptimalResult, OptimalSolver};
use crate::stop::{Halt, Stop, StopOnPanic};

/// With more ways to fill in what is open, they aren't searched one by one.
pub(super) const MOST_WAYS: usize = 1 << 16;

/// Lengths whose search takes fewer nodes than this are searched as they are.
const QUICK: f64 = 1e7;

/// How many times as long as the length before it one takes to search, about.
const GROWTH: f64 = 45.0;

/// How many nodes the optimal solver searches in the time this one searches one.
const OPTIMAL_SPEED: f64 = 4.0;

/// What the threads of a search share.
pub(super) struct Shared<'a> {
    pub(super) halt: Halt<'a>,
    pub(super) wanted: usize,
    pub(super) found: Mutex<Vec<Vec<Move>>>,
    #[allow(clippy::type_complexity)]
    pub(super) on_solution: Mutex<&'a mut (dyn FnMut(&[Move]) + Send)>,
}

impl Shared<'_> {
    /// Records sequences to the goal, of the length being searched.
    fn add(&self, paths: Vec<Vec<Move>>) {
        let mut all = self.found.lock().unwrap();
        for path in paths {
            if self.halt.check() {
                return;
            }
            if !all.contains(&path) {
                (self.on_solution.lock().unwrap())(&path);
                all.push(path);
                if all.len() == self.wanted {
                    self.halt.stop();
                }
            }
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
            self.stopped = self.shared.halt.check();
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
        self.stopped = self.shared.halt.stop.load(Ordering::Relaxed);
    }
}

impl GoalSolver {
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
            halt: Halt::new(
                options.time_limit.and_then(|d| start.checked_add(d)),
                [options.stop.as_ref().map(Stop::flag), None],
            ),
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
            if shared.halt.check() {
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
            if shared.halt.stop.load(Ordering::Relaxed) {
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
            finished: solutions.len() >= shared.wanted || !shared.halt.was_cut_short(),
            solutions,
            nodes,
            elapsed: start.elapsed(),
        }
    }

    /// Every sequence of exactly `d` moves, split over threads by the last moves.
    pub(super) fn iteration(&self, d: usize, threads: usize, shared: &Shared<'_>) -> u64 {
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
                    let _guard = StopOnPanic(&shared.halt.stop);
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

    /// Every sequence of exactly `d` moves, by those that solve each of `ways`.
    pub(super) fn each(
        &self,
        solver: &OptimalSolver,
        ways: &[(Cube, SignedPerm)],
        d: usize,
        threads: usize,
        shared: &Shared<'_>,
    ) -> u64 {
        let mut nodes = 0;
        for (rest, held) in ways {
            if shared.halt.check() {
                break;
            }
            nodes += solver.of_length(rest, d, threads, &shared.halt, &mut |path| {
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
        nodes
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
        let Some(ways) = self.ways.as_ref().filter(|w| !w.is_empty()) else {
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
