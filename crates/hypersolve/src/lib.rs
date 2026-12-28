//! Fast, optimal and bounded solvers for the 2^4 Rubik's cube.
//!
//! - [`fast`]: short solutions quickly, improving while time allows.
//! - [`optimal`]: optimal and n-shortest solutions, and proven lower bounds.
//! - [`bounds`]: both at once, the fast solver from above and the optimal search
//!   from below, until they meet.
//! - [`scramble`]: random-state scrambles, checkable against a key.
//!
//! Every search can be stopped from another thread with a [`Stop`] handle.

pub mod bounds;
pub mod fast;
pub mod optimal;
pub mod scramble;
mod stop;
pub mod tables;
mod two_phase;

pub use bounds::{BoundsOptions, BoundsResult, BoundsSolver, Progress};
pub use fast::{FastOptions, FastResult, FastSolver};
pub use optimal::{
    DistanceTable, FRONTIER_RADIUS, OptimalConfig, OptimalOptions, OptimalResult, OptimalSolver,
    OptimalTables,
};
pub use scramble::Scramble;
pub use stop::Stop;
pub use tables::{FastConfig, FastTables};

/// Compiles the examples in the README.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
