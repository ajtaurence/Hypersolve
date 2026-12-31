//! Ever shorter sequences: from the most promising nodes, and by filling in what is open.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hypersolve_core::goal::Fillings;
use hypersolve_core::moves::to_moves;
use hypersolve_core::{Cube, Move, SignedPerm};
use hypersolve_tables::h1_ball::RADIUS;
use rand::rngs::ThreadRng;

use super::{GoalSolver, MAX_LENGTH, MOST_THREADS, Start};
use crate::fast::{FastOptions, FastSolver};
use crate::stop::{Stop, StopOnPanic};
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
            few: Mutex::new(fast.and_then(|_| self.ways(FEW))),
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
    /// The ways to fill in what is open, if there are few, without those done.
    few: Mutex<Option<Vec<(Cube, SignedPerm)>>>,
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
        // Few states are worth all the time there is, and without its table, the quick search
        // finds nothing. Otherwise, only a first solution comes from here.
        let mut few = self.few.lock().unwrap();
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
        if let Some(few) = &mut *few {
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
        let mut rng = rand::rng();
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
