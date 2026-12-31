//! Ever shorter sequences: from the most promising nodes, and by filling in what is open.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hypersolve_core::goal::Fillings;
use hypersolve_core::moves::to_moves;
use hypersolve_core::{Cube, Move, SignedPerm};
use hypersolve_tables::h1_ball::RADIUS;
use hypersolve_tables::parallel::MOST_THREADS;
use rand::rngs::ThreadRng;

use super::{GoalSolver, Start};
use crate::deepen::{MAX_LENGTH, OnSolution};
use crate::fast::{FastOptions, FastSolver};
use crate::stop::{Halt, StopOnPanic};
use crate::two_phase::ROUNDS;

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

impl GoalSolver {
    /// Looks for ever shorter sequences within `options` (all but its `images`), calling
    /// `on_solution` with each one shorter than those before. Without `fast`, it may find none
    /// if the goal is far. Returns whether it ended by itself, with nothing more to try or the
    /// target reached; it always does if there is no `stop` or time limit.
    pub fn improve(
        &self,
        fast: Option<&FastSolver>,
        options: &FastOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
    ) -> bool {
        let halt = Halt::new(options.time_limit, options.stop.as_ref(), None);
        let threads = options.threads.clamp(1, MOST_THREADS);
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
            halt: &halt,
            target: options.target_length.unwrap_or(0),
            best: AtomicUsize::new(options.max_length.unwrap_or(MAX_LENGTH).min(MAX_LENGTH) + 1),
            few: Mutex::new(fast.and_then(|_| self.ways(FEW))),
            tried: Mutex::default(),
            on_solution: Mutex::new(on_solution),
        };
        // Only the caller can end the last round.
        let last = (options.time_limit.is_some() || options.stop.is_some()).then_some(None);
        for width in widths.into_iter().chain(last) {
            let start = Instant::now();
            if let Some(width) = width
                && let Some(path) = self.beam(width, threads, search.best(), &halt)
            {
                search.report(&path);
            }
            // As long again for the other way, while it may do better, and in the end as long
            // as there is.
            let limit = width.map(|_| start.elapsed().max(FILL_TIME));
            if let Some(fast) = fast {
                search.run(fast, limit);
            }
            if halt.check() {
                return !halt.was_cut_short();
            }
        }
        true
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
    halt: &'a Halt<'a>,
    /// A sequence this short is enough.
    target: usize,
    /// The length to beat.
    best: AtomicUsize,
    /// The ways to fill in what is open, if there are few, without those done.
    few: Mutex<Option<Vec<(Cube, SignedPerm)>>>,
    /// The rounds of the two-phase search done for the way between two states.
    tried: Mutex<HashMap<Cube, usize>>,
    on_solution: Mutex<OnSolution<'a>>,
}

impl Fill<'_> {
    fn best(&self) -> usize {
        self.best.load(Ordering::Relaxed)
    }

    /// Tries states for as long as `limit`, or while they may give something shorter.
    fn run(&self, fast: &FastSolver, limit: Option<Duration>) {
        let useless = || self.best() <= FILL_ABOVE;
        if useless() || self.halt.check() {
            return;
        }
        // Few states are worth all the time there is, and without its table, the quick search
        // finds nothing. Otherwise, only a first solution comes from here.
        let mut few = self.few.lock().unwrap();
        let more = few.as_ref().map_or(Duration::ZERO, |_| FEW_TIME);
        let halt = self.halt.within(limit.map(|d| d + more));
        let done = || useless() || halt.check();
        let solve = |rest: &Cube, held, time_limit: Option<Duration>| {
            let options = FastOptions {
                threads: self.threads,
                max_length: Some(self.best() - 1),
                time_limit,
                ..FastOptions::default()
            };
            let found = &mut |path: &[Move]| self.found(path, held);
            fast.solve_within(rest, &options, found, Some(&halt))
                .exhausted
        };
        if let Some(few) = &mut *few {
            // As long for each, and if there is no end to it, twice as long every time.
            let each = |left: Duration| left / few.len().max(1) as u32;
            let mut time = halt.left().map_or(FEW_TIME, each);
            while !done() && !few.is_empty() {
                let one = few.len() == 1;
                // Until nothing shorter is left to find for it.
                few.retain(|(rest, held)| done() || !solve(rest, *held, (!one).then_some(time)));
                time = time.saturating_mul(2);
            }
            return;
        }
        let mut rng = rand::rng();
        let mut first = self.best() == MAX_LENGTH + 1;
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
                    let _guard = StopOnPanic(&halt.stop);
                    let mut rng = rand::rng();
                    // States in a row that have been searched in full.
                    let mut exhausted = 0;
                    while !done() {
                        let Some((rest, held)) = self.random(&mut rng) else {
                            return;
                        };
                        let best = self.best();
                        let rounds = self.rounds(rest, best);
                        if rounds.is_empty() {
                            exhausted += 1;
                            if exhausted == ALL_TRIED {
                                halt.stop();
                            }
                            continue;
                        }
                        exhausted = 0;
                        if let Some(path) = fast.solve_rounds(&rest, best - 1, rounds, &halt) {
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
        if path.len() < self.best() {
            self.best.store(path.len(), Ordering::Relaxed);
            on_solution(path);
            if path.len() <= self.target {
                self.halt.stop();
            }
        }
    }
}
