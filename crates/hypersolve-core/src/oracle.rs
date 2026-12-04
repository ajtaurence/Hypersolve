//! A slow, obviously-correct reference model of the puzzle.
//!
//! Each piece carries the rotation of 4-space that takes it from its home to where it
//! is now. A twist left-multiplies the rotation of every piece it moves. Fast models
//! are tested against this one.

use crate::a4::A4;
use crate::cube::Cube;
use crate::geometry::{
    N_POSITIONS, REFERENCE_VERTEX, SignedPerm, position_frame, position_index, position_vector,
};
use crate::twist::Twist;

/// The reference model: the rotation of each piece, indexed by its home position.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Oracle {
    pub pieces: [SignedPerm; N_POSITIONS],
}

impl Default for Oracle {
    fn default() -> Self {
        Oracle::SOLVED
    }
}

/// The orientation of a piece with rotation `g` from home `h`, now at position `p`.
pub(crate) fn orientation(g: SignedPerm, h: u8, p: u8) -> A4 {
    let o = position_frame(p)
        .inverse()
        .compose(g)
        .compose(position_frame(h));
    debug_assert_eq!(o.apply(REFERENCE_VERTEX), REFERENCE_VERTEX);
    A4::from_perm(o.perm()).expect("orientation is an even axis permutation")
}

/// The rotation fixing the reference vertex with orientation `a`.
pub(crate) fn orientation_rotation(a: A4) -> SignedPerm {
    let perm = a.perm();
    let signs: [i8; 4] =
        std::array::from_fn(|i| REFERENCE_VERTEX[perm[i] as usize] * REFERENCE_VERTEX[i]);
    let mut neg = 0;
    for (i, s) in signs.iter().enumerate() {
        if *s < 0 {
            neg |= 1 << i;
        }
    }
    SignedPerm::new(perm, neg).unwrap()
}

impl Oracle {
    pub const SOLVED: Oracle = Oracle {
        pieces: [SignedPerm::IDENTITY; N_POSITIONS],
    };

    /// Current position of the piece whose home is `h`.
    pub fn position_of(&self, h: u8) -> u8 {
        position_index(self.pieces[h as usize].apply(position_vector(h)))
    }

    /// Applies a physical twist.
    pub fn twist(&mut self, t: Twist) {
        for h in 0..N_POSITIONS as u8 {
            if t.affects(self.position_of(h)) {
                self.pieces[h as usize] = t.rotation().compose(self.pieces[h as usize]);
            }
        }
    }

    /// Rotates the whole puzzle by `r`.
    pub fn rotate(&mut self, r: SignedPerm) {
        for g in &mut self.pieces {
            *g = r.compose(*g);
        }
    }

    /// Rotates the whole puzzle so the reference piece (home 15) is solved. Returns the
    /// frame `f` it was in, so that the state before equals `f` applied to the state after.
    pub fn normalize(&mut self) -> SignedPerm {
        let frame = self.pieces[15];
        self.rotate(frame.inverse());
        frame
    }

    /// Whether the puzzle is solved up to a whole-puzzle rotation.
    pub fn is_solved(&self) -> bool {
        self.pieces.iter().all(|&g| g == self.pieces[0])
    }

    /// The normalized state in the fast model.
    pub fn to_cube(&self) -> Cube {
        let mut o = *self;
        o.normalize();
        let mut pieces = [0; N_POSITIONS];
        let mut orientations = [A4::IDENTITY; N_POSITIONS];
        for h in 0..N_POSITIONS as u8 {
            let p = o.position_of(h);
            pieces[p as usize] = h;
            orientations[p as usize] = orientation(o.pieces[h as usize], h, p);
        }
        Cube::from_parts_unchecked(pieces, orientations)
    }

    pub fn from_cube(cube: &Cube) -> Oracle {
        let mut o = Oracle::SOLVED;
        for p in 0..N_POSITIONS as u8 {
            let h = cube.piece_at(p);
            o.pieces[h as usize] = position_frame(p)
                .compose(orientation_rotation(cube.orientation_at(p)))
                .compose(position_frame(h).inverse());
        }
        o
    }
}
