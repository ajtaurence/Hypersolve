//! Coordinates, distance tables and their on-disk format.
//!
//! - [`coord`]: projections of the state space that moves act on.
//! - [`table`]: packed distance tables built by parallel breadth-first search.
//! - [`ball`]: every state near solved with its distance, to check the solvers against.
//! - [`class_ball`]: every state near solved, up to symmetry, with its distance.
//! - [`descent`] and [`near`]: the forms of distance tables the fast solver reads.
//! - [`cell_filter`]: a filter for every state near solved, looked up by all the twists of a
//!   cell at once.
//! - [`h1_ball`]: the states of H1 near solved, for the fast solver's two-phase search.
//! - [`subgroup`]: the subgroup chain G ⊃ H1 ⊃ KI ⊃ H3, its moves and coordinates.
//! - [`parallel`]: sharing work between threads.
//! - [`file`](mod@file) and [`store`]: versioned, checksummed, memory-mapped table files.

#[cfg(not(target_pointer_width = "64"))]
compile_error!("the tables need a 64-bit target");

pub mod ball;
pub mod cell_filter;
pub mod class_ball;
pub mod coord;
pub mod descent;
pub mod file;
pub mod h1_ball;
pub mod near;
pub mod parallel;
pub mod store;
pub mod subgroup;
pub mod table;
