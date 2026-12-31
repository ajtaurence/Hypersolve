//! One length after another, for the shortest sequences and lower bounds.

use std::sync::Arc;

use hypersolve_core::moves::to_moves;
use hypersolve_core::sequence::Recent;
use hypersolve_core::{Cube, Move, SignedPerm};
use hypersolve_tables::parallel::share;

use super::tables::{bits, index, put_before};
use super::{GoalSolver, Start};
use crate::deepen::{Found, MAX_LENGTH, deepen};
use crate::optimal::{DistanceTable, OptimalOptions, OptimalResult, OptimalSolver};
use crate::stop::StopOnPanic;

/// With more ways to fill in what is open, they aren't searched one by one.
pub(super) const MOST_WAYS: usize = 1 << 16;

/// Lengths whose search takes fewer nodes than this are searched as they are.
const QUICK: f64 = 1e7;

/// How many times as long as the length before it one takes to search, about.
const GROWTH: f64 = 45.0;

/// How many nodes the optimal solver searches in the time this one searches one.
const OPTIMAL_SPEED: f64 = 4.0;

/// Part of a sequence, from the end.
#[derive(Clone)]
struct Node {
    /// What it does to the solved puzzle.
    y: Cube,
    /// Of the sequence filter.
    state: Recent,
    /// Its moves, last first.
    path: Vec<Move>,
}

struct Worker<'a, 's> {
    solver: &'a GoalSolver,
    found: &'a Found<'s>,
    path: Vec<Move>,
    nodes: u64,
    next_check: u64,
    stopped: bool,
}

impl Worker<'_, '_> {
    fn should_stop(&mut self) -> bool {
        if !self.stopped && self.nodes >= self.next_check {
            self.next_check = self.nodes + 4096;
            self.stopped = self.found.halt.check();
        }
        self.stopped
    }

    /// Every sequence of `left` more moves.
    fn search(&mut self, y: &Cube, left: u8, state: Recent) {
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
            self.search(&m.cube().then(y), left - 1, state.then(i));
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
        for path in self.solver.solutions(y, &self.path) {
            self.found.add(&path);
        }
        self.stopped = self.found.halt.is_stopped();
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
        let first = usize::from(self.bound(&Cube::SOLVED));
        // If any one move does it, every longer sequence was there on the way.
        let last = match Move::all().all(|m| self.is_met_after(&[m])) {
            true => 1,
            false => MAX_LENGTH,
        };
        let mut each = Each {
            optimal,
            solver: None,
            ways: None,
            nodes: 0.0,
        };
        let on_lower = &mut |d| {
            on_depth(d);
            false
        };
        let threads = options.threads;
        deepen(
            first..=last,
            options,
            None,
            on_solution,
            on_lower,
            |d, found| {
                if let Some((solver, ways)) = each.quicker(self, d) {
                    let nodes = self.each(solver, ways, d, threads, found);
                    // Had it been searched the other way.
                    each.nodes *= GROWTH;
                    return nodes;
                }
                let nodes = self.iteration(d, threads, found);
                each.nodes = nodes as f64 * GROWTH;
                nodes
            },
        )
    }

    /// Every sequence of exactly `d` moves, split over threads by the last moves.
    pub(super) fn iteration(&self, d: usize, threads: usize, found: &Found<'_>) -> u64 {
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
                            state: n.state.then(i),
                            path,
                        });
                    }
                }
            }
            roots = next;
        }
        let nodes = share(roots.len(), 1, threads, |chunks| {
            let _guard = StopOnPanic(&found.halt.stop);
            let mut w = Worker {
                solver: self,
                found,
                path: Vec::new(),
                nodes: 0,
                next_check: 0,
                stopped: false,
            };
            for n in chunks.flat_map(|r| &roots[r]) {
                w.path.clone_from(&n.path);
                w.search(&n.y, left, n.state);
                if w.stopped {
                    break;
                }
            }
            w.nodes
        });
        nodes.into_iter().sum()
    }

    /// Every sequence of exactly `d` moves, by those that solve each of `ways`.
    pub(super) fn each(
        &self,
        solver: &OptimalSolver,
        ways: &[(Cube, SignedPerm)],
        d: usize,
        threads: usize,
        found: &Found<'_>,
    ) -> u64 {
        let mut nodes = 0;
        for (rest, held) in ways {
            if found.halt.check() {
                break;
            }
            nodes += solver.of_length(rest, d, threads, &found.halt, &mut |path| {
                let (path, _) = to_moves(path.iter().map(|m| m.twist().conjugated(*held)));
                if !(1..path.len()).any(|n| self.is_met_after(&path[..n])) {
                    assert!(
                        self.is_met_after(&path),
                        "goal solver produced a wrong solution"
                    );
                    found.add(&path);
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
