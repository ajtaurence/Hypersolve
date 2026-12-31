//! What searches of one length after another have in common.

use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::sync::Mutex;
use std::time::Instant;

use hypersolve_core::Move;

use crate::optimal::{OptimalOptions, OptimalResult};
use crate::stop::Halt;

/// The longest sequences searched for.
pub(crate) const MAX_LENGTH: usize = 64;

/// Called with each solution.
pub(crate) type OnSolution<'a> = &'a mut (dyn FnMut(&[Move]) + Send);

/// The solutions so far, shared by the threads that look for them.
pub(crate) struct Found<'a> {
    pub halt: Halt<'a>,
    /// Ends the search when there are this many.
    wanted: usize,
    solutions: Mutex<Solutions<'a>>,
}

struct Solutions<'a> {
    list: Vec<Vec<Move>>,
    seen: HashSet<Vec<Move>>,
    on_solution: OnSolution<'a>,
}

impl<'a> Found<'a> {
    pub fn new(halt: Halt<'a>, wanted: usize, on_solution: OnSolution<'a>) -> Found<'a> {
        Found {
            halt,
            wanted,
            solutions: Mutex::new(Solutions {
                list: Vec::new(),
                seen: HashSet::new(),
                on_solution,
            }),
        }
    }

    /// Records a solution, unless it is there or the search is over.
    pub fn add(&self, path: &[Move]) {
        let mut s = self.solutions.lock().unwrap();
        if self.halt.check() || !s.seen.insert(path.to_vec()) {
            return;
        }
        (s.on_solution)(path);
        s.list.push(path.to_vec());
        if s.list.len() == self.wanted {
            self.halt.stop();
        }
    }

    fn is_empty(&self) -> bool {
        self.solutions.lock().unwrap().list.is_empty()
    }

    pub fn into_list(self) -> Vec<Vec<Move>> {
        self.solutions.into_inner().unwrap().list
    }
}

/// Searches one length after another. `search` adds every solution of a length to what is
/// found, unless told to stop, and returns the number of nodes. Before each length, until
/// there is a solution, `on_lower` is called with it: it is then a proven lower bound, as the
/// first of `lengths` has to be. The search ends if it returns true, or when `outer` does.
pub(crate) fn deepen(
    lengths: RangeInclusive<usize>,
    options: &OptimalOptions,
    outer: Option<&Halt<'_>>,
    on_solution: OnSolution<'_>,
    on_lower: &mut dyn FnMut(usize) -> bool,
    mut search: impl FnMut(usize, &Found<'_>) -> u64,
) -> OptimalResult {
    let start = Instant::now();
    let wanted = options.max_solutions.max(1);
    let halt = Halt::new(options.time_limit, options.stop.as_ref(), outer);
    let found = Found::new(halt, wanted, on_solution);
    let (first, last) = lengths.into_inner();
    let mut lower = first;
    let mut nodes = 0;
    for d in first..=options.max_length.map_or(last, |n| n.min(last)) {
        let none = found.is_empty();
        if none && on_lower(d) {
            found.halt.cut_short();
        }
        if found.halt.check() {
            break;
        }
        nodes += search(d, &found);
        if found.halt.is_stopped() {
            break;
        }
        if none && found.is_empty() {
            lower = d + 1;
        }
    }
    let cut_short = found.halt.was_cut_short();
    let solutions = found.into_list();
    OptimalResult {
        lower_bound: solutions.first().map_or(lower, Vec::len),
        finished: solutions.len() >= wanted || !cut_short,
        solutions,
        nodes,
        elapsed: start.elapsed(),
    }
}
