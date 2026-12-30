//! Proven lower and upper bounds, worked from both ends at once.
//!
//! The fast solver works down from above: each solution it finds is an upper bound,
//! and it keeps looking for shorter ones. The optimal solver works up from below: it
//! exhausts one length at a time, and every length it rules out raises the lower
//! bound. They share the threads and stop when the bounds meet (the best solution is
//! then optimal) or the time runs out.
//!
//! By default both sides get every thread and the OS shares the cores between them.
//! Fixed splits did no better on upper bounds, and a pass that rules out (or finds)
//! a length needs as much of the machine as it can get.
//!
//! Each side does what it is good at. For a state 14–20 moves from solved, the fast
//! solver finds solutions within a move or two of optimal in seconds, while an IDA*
//! pass at those depths would take days. Ruling lengths out is something only the
//! optimal search can do. On random states the bounds do not meet (about 12 and 18
//! after 30 s); for states up to about 12 moves they do.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

use crate::fast::{FastOptions, FastSolver};
use crate::optimal::{OptimalOptions, OptimalSolver, OptimalTables};
use crate::stop::{Stop, StopOnPanic};
use crate::tables::FastTables;

/// How to run a bounds search.
#[derive(Clone, Debug)]
pub struct BoundsOptions {
    /// Threads for the fast solver.
    pub fast_threads: usize,
    /// Threads for the optimal search, running at the same time.
    pub optimal_threads: usize,
    /// Stop after this long; `None` to run until the bounds meet (which, for a
    /// random state, is never).
    pub time_limit: Option<Duration>,
    /// Stops the search when set (the bounds so far are returned).
    pub stop: Option<Stop>,
}

impl Default for BoundsOptions {
    fn default() -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        BoundsOptions {
            fast_threads: threads,
            optimal_threads: threads,
            time_limit: Some(Duration::from_secs(10)),
            stop: None,
        }
    }
}

/// The bounds when a search ends.
#[derive(Clone, Debug)]
pub struct BoundsResult {
    /// Proven: no solution is shorter than this.
    pub lower: usize,
    /// The shortest solution found: its length is the upper bound.
    pub solution: Option<Vec<Move>>,
    pub elapsed: Duration,
}

impl BoundsResult {
    /// The length of the best solution.
    pub fn upper(&self) -> Option<usize> {
        self.solution.as_ref().map(Vec::len)
    }

    /// Whether the bounds met, so the solution is optimal.
    pub fn is_optimal(&self) -> bool {
        self.upper() == Some(self.lower)
    }
}

/// A change in the bounds during a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress<'a> {
    /// Proven: no solution is shorter than this.
    pub lower: usize,
    /// The best solution so far, a witness for the upper bound.
    pub witness: Option<&'a [Move]>,
    pub elapsed: Duration,
}

impl Progress<'_> {
    /// The upper bound: the witness's length.
    pub fn upper(&self) -> Option<usize> {
        self.witness.map(<[Move]>::len)
    }
}

/// Fast and optimal solvers run together.
#[derive(Debug)]
pub struct BoundsSolver {
    fast: FastSolver,
    optimal: OptimalSolver,
}

/// What both sides share.
struct Control<'a> {
    start: Instant,
    stop: AtomicBool,
    /// Lower bound and best solution.
    state: Mutex<(usize, Option<Vec<Move>>)>,
    #[allow(clippy::type_complexity)]
    on_progress: Mutex<&'a mut (dyn FnMut(&Progress<'_>) + Send)>,
}

impl Control<'_> {
    fn report(&self, lower: usize, best: &Option<Vec<Move>>) {
        let p = Progress {
            lower,
            witness: best.as_deref(),
            elapsed: self.start.elapsed(),
        };
        (self.on_progress.lock().unwrap())(&p);
        if p.upper().is_some_and(|u| u <= lower) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    fn offer_solution(&self, solution: &[Move]) {
        let mut state = self.state.lock().unwrap();
        if state.1.as_ref().is_none_or(|b| solution.len() < b.len()) {
            state.1 = Some(solution.to_vec());
            self.report(state.0, &state.1);
        }
    }

    /// Records that no solution is shorter than `d`; returns whether to stop.
    fn raise_lower(&self, d: usize) -> bool {
        let mut state = self.state.lock().unwrap();
        if d > state.0 {
            state.0 = d;
            self.report(state.0, &state.1);
        }
        self.stop.load(Ordering::SeqCst)
    }
}

impl BoundsSolver {
    pub fn new(fast: FastSolver, optimal: OptimalSolver) -> BoundsSolver {
        BoundsSolver { fast, optimal }
    }

    /// Loads both solvers' tables (about 2.7 GB) from `store`, building any that are
    /// missing.
    pub fn load(store: &TableStore, options: BuildOptions<'_>) -> BoundsSolver {
        BoundsSolver::new(
            FastSolver::new(FastTables::load(store, options)),
            OptimalSolver::new(OptimalTables::load(store, options)),
        )
    }

    pub fn fast(&self) -> &FastSolver {
        &self.fast
    }

    pub fn optimal(&self) -> &OptimalSolver {
        &self.optimal
    }

    /// Bounds the distance of `cube`.
    pub fn solve(&self, cube: &Cube, options: &BoundsOptions) -> BoundsResult {
        self.solve_with(cube, options, &mut |_| {})
    }

    /// Like [`BoundsSolver::solve`], calling `on_progress` whenever a bound improves,
    /// with the solution that witnesses the current upper bound.
    pub fn solve_with(
        &self,
        cube: &Cube,
        options: &BoundsOptions,
        on_progress: &mut (dyn FnMut(&Progress<'_>) + Send),
    ) -> BoundsResult {
        let control = Control {
            start: Instant::now(),
            stop: AtomicBool::new(false),
            state: Mutex::new((0, None)),
            on_progress: Mutex::new(on_progress),
        };
        let fast = FastOptions {
            threads: options.fast_threads.max(1),
            images: None,
            time_limit: options.time_limit,
            target_length: None,
            max_length: None,
            stop: options.stop.clone(),
        };
        let optimal = OptimalOptions {
            threads: options.optimal_threads.max(1),
            max_solutions: 1,
            max_length: None,
            time_limit: options.time_limit,
            stop: options.stop.clone(),
        };
        std::thread::scope(|s| {
            let c = &control;
            // Whichever side panics, the other has to stop.
            let _guard = StopOnPanic(&c.stop);
            s.spawn(move || {
                let _guard = StopOnPanic(&c.stop);
                self.fast
                    .solve_until(cube, &fast, &mut |sol| c.offer_solution(sol), &c.stop)
            });
            self.optimal.run(
                cube,
                &optimal,
                &mut |sol| c.offer_solution(sol),
                &mut |d| c.raise_lower(d),
                Some(&c.stop),
            );
            // Converged, out of time, or (rarely) every length up to the cap ruled
            // out: the fast side has nothing more to add.
            c.stop.store(true, Ordering::SeqCst);
        });
        let (lower, solution) = control.state.into_inner().unwrap();
        BoundsResult {
            lower,
            solution,
            elapsed: control.start.elapsed(),
        }
    }
}
