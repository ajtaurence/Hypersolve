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
fn orientation(g: SignedPerm, h: u8, p: u8) -> A4 {
    let o = position_frame(p)
        .inverse()
        .compose(g)
        .compose(position_frame(h));
    debug_assert_eq!(o.apply(REFERENCE_VERTEX), REFERENCE_VERTEX);
    A4::from_perm(o.perm()).expect("orientation is an even axis permutation")
}

/// The byte of a [`Cube`] for the piece with rotation `g` from home `h`, now at position `p`.
pub(crate) fn piece_byte(g: SignedPerm, h: u8, p: u8) -> u8 {
    h | orientation(g, h, p).index() << 4
}

/// The rotation of the piece that byte `b` of a [`Cube`] puts at position `p`.
pub(crate) fn piece_rotation(b: u8, p: u8) -> SignedPerm {
    let o = A4::new(b >> 4).expect("an orientation");
    position_frame(p)
        .compose(orientation_rotation(o))
        .compose(position_frame(b & 15).inverse())
}

/// The rotation fixing the reference vertex with orientation `a`.
fn orientation_rotation(a: A4) -> SignedPerm {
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

    /// The solved puzzle, rotated as a whole by `r`.
    pub fn rotated(r: SignedPerm) -> Oracle {
        Oracle {
            pieces: [r; N_POSITIONS],
        }
    }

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

    /// The state reached by doing the twists that reach `self`, then those that reach
    /// `next`. Twists move pieces by where they are, so the piece that `self` leaves
    /// at position `p` then turns as `next` turns the piece starting at `p`.
    pub fn then(&self, next: &Oracle) -> Oracle {
        let mut out = *self;
        for h in 0..N_POSITIONS as u8 {
            let p = self.position_of(h);
            out.pieces[h as usize] = next.pieces[p as usize].compose(self.pieces[h as usize]);
        }
        out
    }

    /// The state reached by the inverse of any sequence reaching `self`, so that
    /// `self.then(&self.inverse())` is solved exactly.
    pub fn inverse(&self) -> Oracle {
        let mut out = *self;
        for h in 0..N_POSITIONS as u8 {
            out.pieces[self.position_of(h) as usize] = self.pieces[h as usize].inverse();
        }
        out
    }

    /// `self` seen through symmetry `s` (a rotation or reflection of 4-space): the
    /// state reached by the sequence reaching `self` with each twist conjugated by `s`.
    pub fn conjugate(&self, s: SignedPerm) -> Oracle {
        let mut out = *self;
        for h in 0..N_POSITIONS as u8 {
            let image = position_index(s.apply(position_vector(h)));
            out.pieces[image as usize] = s.compose(self.pieces[h as usize]).compose(s.inverse());
        }
        out
    }

    /// Whether the puzzle is solved up to a whole-puzzle rotation.
    pub fn is_solved(&self) -> bool {
        self.pieces.iter().all(|&g| g == self.pieces[0])
    }

    /// The normalized state in the fast model.
    pub fn to_cube(&self) -> Cube {
        let mut o = *self;
        o.normalize();
        Cube::from_bytes_unchecked(o.bytes())
    }

    /// What is at each position, as bytes of a [`Cube`], but not normalized.
    pub(crate) fn bytes(&self) -> [u8; N_POSITIONS] {
        let mut bytes = [0; N_POSITIONS];
        for h in 0..N_POSITIONS as u8 {
            let p = self.position_of(h);
            bytes[p as usize] = piece_byte(self.pieces[h as usize], h, p);
        }
        bytes
    }

    /// The state that has these [`Oracle::bytes`].
    pub(crate) fn from_bytes(bytes: &[u8; N_POSITIONS]) -> Oracle {
        let mut o = Oracle::SOLVED;
        for (p, &b) in bytes.iter().enumerate() {
            o.pieces[usize::from(b & 15)] = piece_rotation(b, p as u8);
        }
        o
    }

    pub fn from_cube(cube: &Cube) -> Oracle {
        Oracle::from_bytes(&cube.bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Face;
    use crate::twist::{Layer, cell_twists};

    /// A deterministic jumble of twists of every cell and layer choice.
    fn twists(n: usize, seed: usize) -> Vec<Twist> {
        let mut all = Vec::new();
        for f in Face::ALL {
            for &(rot, _) in cell_twists(f) {
                for layer in [Layer::This, Layer::Both] {
                    all.push(Twist::new(f, rot, layer).unwrap());
                }
            }
        }
        (0..n)
            .map(|i| all[(i * 37 + seed * 101 + 11) % all.len()])
            .collect()
    }

    fn reach(ts: &[Twist]) -> Oracle {
        let mut o = Oracle::SOLVED;
        for &t in ts {
            o.twist(t);
        }
        o
    }

    #[test]
    fn then_inverse_and_conjugate_match_sequences() {
        for seed in 0..20 {
            let (a, b) = (twists(15, seed), twists(9, seed + 50));
            let (x, y) = (reach(&a), reach(&b));
            let ab: Vec<Twist> = a.iter().chain(&b).copied().collect();
            assert_eq!(x.then(&y), reach(&ab));
            let inv: Vec<Twist> = a.iter().rev().map(Twist::inverse).collect();
            assert_eq!(x.inverse(), reach(&inv));
            assert_eq!(x.then(&x.inverse()), Oracle::SOLVED);
            for &s in SignedPerm::all().iter().step_by(7) {
                let conj: Vec<Twist> = a.iter().map(|t| t.conjugated(s)).collect();
                assert_eq!(x.conjugate(s), reach(&conj), "{s:?}");
            }
        }
    }
}
