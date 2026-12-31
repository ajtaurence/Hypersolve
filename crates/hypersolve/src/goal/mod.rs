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
//!   the [`OptimalSolver`](crate::OptimalSolver) can search each of them, which is far quicker.
//! - [`GoalSolver::improve`] goes on from the most promising nodes of each length only,
//!   more of them each time, for short sequences where a search of them all is hopeless.
//!   That finds little if the goal is far. Then it fills in what is open at random, many
//!   times, and has the [`FastSolver`](crate::FastSolver) try each for a moment.

mod beam;
mod exact;
mod improve;
mod tables;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use hypersolve_core::goal::{Backward, Keys, Towards};
use hypersolve_core::moves::to_moves;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Goal, Move, SignedPerm};

use self::tables::{Bound, Near, Prepend, index, prepend, triples};

/// More threads than this are of no use.
const MOST_THREADS: usize = 1024;

/// The longest sequences searched for.
const MAX_LENGTH: usize = 64;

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
}
