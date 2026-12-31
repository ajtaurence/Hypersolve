//! Fast, optimal and bounded solvers for the 2^4 Rubik's cube.
//!
//! - [`fast`]: short solutions quickly, improving while time allows.
//! - [`optimal`]: optimal and n-shortest solutions, and proven lower bounds.
//! - [`bounds`]: both at once, the fast solver from above and the optimal search
//!   from below, until they meet.
//! - [`scramble`]: random-state scrambles, checkable against a key.
//!
//! Every search can be stopped from another thread with a [`Stop`] handle.
//!
//! What most programs need of the puzzle ([`hypersolve_core`]) and the solvers' tables
//! ([`hypersolve_tables`]) can be used from here, as can both crates as a whole, so there
//! is no need to depend on them too.

pub mod bounds;
mod deepen;
pub mod fast;
pub mod goal;
pub mod optimal;
pub mod scramble;
mod stop;
pub mod tables;
mod two_phase;

pub use bounds::{BoundsOptions, BoundsResult, BoundsSolver, Progress};
pub use fast::{FastOptions, FastResult, FastSolver};
pub use goal::GoalSolver;
pub use hypersolve_core::moves::to_moves;
pub use hypersolve_core::notation::parse_sequence;
pub use hypersolve_core::{self, Cube, Move, Notation, Twist};
pub use hypersolve_tables;
pub use hypersolve_tables::store::TableStore;
pub use hypersolve_tables::table::{BuildOptions, TableEvent, TableStage};
pub use optimal::{
    DistanceTable, OptimalConfig, OptimalOptions, OptimalResult, OptimalSolver, OptimalTables,
};
pub use scramble::Scramble;
pub use stop::Stop;
pub use tables::{FastConfig, FastTables};

/// Compiles the examples in the README.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
