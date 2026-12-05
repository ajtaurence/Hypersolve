//! Coordinates, distance tables, filters and their on-disk format.
//!
//! - [`coord`]: projections of the state space that moves act on.
//! - [`table`]: packed distance tables built by parallel breadth-first search.
//! - [`filter`]: binary fuse filters (approximate sets) for balls around solved.
//! - [`subgroup`]: the subgroup chain G ⊃ H1 ⊃ KI ⊃ H3, its moves and coordinates.
//! - [`bound`]: the [`bound::LowerBound`] interface heuristics implement.
//! - [`file`](mod@file) and [`store`]: versioned, checksummed, memory-mapped table files.

pub mod ball;
pub mod bound;
pub mod class_ball;
pub mod coord;
pub mod descent;
pub mod file;
pub mod filter;
pub mod near;
pub mod store;
pub mod subgroup;
pub mod table;
