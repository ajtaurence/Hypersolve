//! Coordinates, distance tables and their on-disk format.
//!
//! - [`coord`]: projections of the state space that moves act on.
//! - [`table`]: packed distance tables built by parallel breadth-first search.
//! - [`class_ball`]: every state near solved, up to symmetry, with its distance.
//! - [`descent`] and [`near`]: the forms of distance tables the fast solver reads.
//! - [`subgroup`]: the subgroup chain G ⊃ H1 ⊃ KI ⊃ H3, its moves and coordinates.
//! - [`file`](mod@file) and [`store`]: versioned, checksummed, memory-mapped table files.

pub mod ball;
pub mod class_ball;
pub mod coord;
pub mod descent;
pub mod file;
pub mod near;
pub mod store;
pub mod subgroup;
pub mod table;
