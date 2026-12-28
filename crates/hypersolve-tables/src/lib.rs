//! Coordinates, distance tables and their on-disk format.
//!
//! - [`coord`]: projections of the state space that moves act on.
//! - [`table`]: packed distance tables built by parallel breadth-first search.
//! - [`class_ball`]: every state near solved, up to symmetry, with its distance.
//! - [`descent`] and [`near`]: the forms of distance tables the fast solver reads.
//! - [`frontier`]: a larger sphere of classes, on disk, to merge with sorted leaves.
//! - [`cell_filter`]: a filter for every state near solved, looked up by all the twists of a
//!   cell at once.
//! - [`h1_ball`]: the states of H1 near solved, for the fast solver's two-phase search.
//! - [`subgroup`]: the subgroup chain G ⊃ H1 ⊃ KI ⊃ H3, its moves and coordinates.
//! - [`file`](mod@file) and [`store`]: versioned, checksummed, memory-mapped table files.

pub mod ball;
pub mod cell_filter;
pub mod class_ball;
pub mod coord;
pub mod descent;
pub mod file;
pub mod frontier;
pub mod h1_ball;
pub mod near;
pub mod store;
pub mod subgroup;
pub mod table;
