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
use std::time::{Duration, Instant};

use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

use crate::fast::{FastOptions, FastSolver};
use crate::optimal::{OptimalOptions, OptimalSolver, OptimalTables};
use crate::stop::{Halt, Stop, StopOnPanic};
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
    halt: Halt<'a>,
    state: Mutex<State<'a>>,
}

struct State<'a> {
    lower: usize,
    best: Option<Vec<Move>>,
    on_progress: &'a mut (dyn FnMut(&Progress<'_>) + Send),
}

impl Control<'_> {
    fn report(&self, state: &mut State<'_>) {
        let p = Progress {
            lower: state.lower,
            witness: state.best.as_deref(),
            elapsed: self.start.elapsed(),
        };
        (state.on_progress)(&p);
        if p.upper().is_some_and(|u| u <= p.lower) {
            self.halt.stop();
        }
    }

    fn offer_solution(&self, solution: &[Move]) {
        let mut state = self.state.lock().unwrap();
        if state.best.as_ref().is_none_or(|b| solution.len() < b.len()) {
            state.best = Some(solution.to_vec());
            self.report(&mut state);
        }
    }

    /// Records that no solution is shorter than `d`; returns whether to stop.
    fn raise_lower(&self, d: usize) -> bool {
        let mut state = self.state.lock().unwrap();
        if d > state.lower {
            state.lower = d;
            self.report(&mut state);
        }
        self.halt.is_stopped()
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
            halt: Halt::new(options.time_limit, options.stop.as_ref(), None),
            state: Mutex::new(State {
                lower: 0,
                best: None,
                on_progress,
            }),
        };
        let fast = FastOptions {
            threads: options.fast_threads,
            time_limit: None,
            ..FastOptions::default()
        };
        let optimal = OptimalOptions {
            threads: options.optimal_threads,
            ..OptimalOptions::default()
        };
        std::thread::scope(|s| {
            let c = &control;
            // Whichever side panics, the other has to stop.
            let _guard = StopOnPanic(&c.halt.stop);
            s.spawn(move || {
                let _guard = StopOnPanic(&c.halt.stop);
                let offer = &mut |sol: &[Move]| c.offer_solution(sol);
                self.fast.solve_within(cube, &fast, offer, Some(&c.halt))
            });
            self.optimal.run(
                cube,
                &optimal,
                &mut |sol| c.offer_solution(sol),
                &mut |d| c.raise_lower(d),
                Some(&c.halt),
            );
            // Converged, out of time, or (rarely) every length up to the cap ruled
            // out: the fast side has nothing more to add.
            c.halt.stop();
        });
        let state = control.state.into_inner().unwrap();
        BoundsResult {
            lower: state.lower,
            solution: state.best,
            elapsed: control.start.elapsed(),
        }
    }
}
