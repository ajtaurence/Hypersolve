//! Puzzle model, moves, notation and symmetry for the 2^4 Rubik's cube.
//!
//! - [`Cube`] is the fast state, normalized so the reference piece LDBO is solved.
//! - [`Move`] is one of the 92 STM generators (twists of cells I, R, U, F).
//! - [`Twist`] is any physical twist, including `{2}` layers and whole-puzzle
//!   rotations; [`moves::to_moves`] reduces twists to generators.
//! - [`oracle::Oracle`] is a slow reference model used to test everything else.

pub mod a4;
pub mod cube;
mod generated;
pub mod geometry;
pub mod goal;
pub mod index;
pub mod kernels;
pub mod moves;
pub mod notation;
pub mod oracle;
pub mod sequence;
pub mod stickers;
pub mod symmetry;
pub mod twist;

pub use a4::A4;
pub use cube::Cube;
pub use geometry::{Face, SignedPerm};
pub use goal::Goal;
pub use index::N_STATES;
pub use moves::{Move, N_MOVES};
pub use notation::Notation;
pub use symmetry::Symmetry;
pub use twist::{Layer, Twist};
