//! Fast, optimal and bounded solvers for the 2^4 Rubik's cube.
//!
//! - [`fast`]: short solutions quickly, improving while time allows.
//! - [`optimal`]: optimal and n-shortest solutions, and proven lower bounds.
//! - [`bounds`]: both at once, the fast solver from above and the optimal search
//!   from below, until they meet.

pub mod bounds;
pub mod fast;
pub mod optimal;
pub mod tables;

pub use bounds::{BoundsOptions, BoundsResult, BoundsSolver, Progress};
pub use fast::{FastOptions, FastResult, FastSolver};
pub use optimal::{OptimalOptions, OptimalResult, OptimalSolver, OptimalTables};
pub use tables::FastTables;
