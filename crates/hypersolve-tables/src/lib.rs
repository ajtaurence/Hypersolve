//! Coordinates, distance tables, filters and their on-disk format.
//!
//! - [`coord`]: projections of the state space that moves act on.
//! - [`table`]: packed distance tables built by parallel breadth-first search.
//! - [`filter`]: binary fuse filters (approximate sets) for balls around solved.
//! - [`bound`]: the [`bound::LowerBound`] interface heuristics implement.
//! - [`file`](mod@file) and [`store`]: versioned, checksummed, memory-mapped table files.

pub mod bound;
pub mod coord;
pub mod file;
pub mod filter;
pub mod store;
pub mod table;
