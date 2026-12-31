//! A slow, obviously correct model of the puzzle, to test the fast ones against.
//!
//! Each piece carries the rotation of 4-space that takes it from its home to where it
//! is now. A twist left-multiplies the rotation of every piece it moves.

use hypersolve_core::{Puzzle, SignedPerm, Twist};

/// The rotation of each piece, by home.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Oracle(pub [SignedPerm; 16]);

impl Oracle {
    pub const SOLVED: Oracle = Oracle([SignedPerm::IDENTITY; 16]);

    pub fn of(p: &Puzzle) -> Oracle {
        Oracle(p.pieces())
    }

    pub fn twist(&mut self, t: Twist) {
        for (h, g) in self.0.iter_mut().enumerate() {
            if t.affects(g.position(h as u8)) {
                *g = t.rotation().compose(*g);
            }
        }
    }

    pub fn after(mut self, twists: &[Twist]) -> Oracle {
        twists.iter().for_each(|&t| self.twist(t));
        self
    }

    /// The state reached by the same twists, each conjugated by `s`.
    pub fn conjugate(&self, s: SignedPerm) -> Oracle {
        let mut out = *self;
        for (h, g) in self.0.iter().enumerate() {
            out.0[usize::from(s.position(h as u8))] = s.compose(*g).compose(s.inverse());
        }
        out
    }
}
