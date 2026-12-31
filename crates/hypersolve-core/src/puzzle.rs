//! The puzzle as someone holds it.

use crate::a4::A4;
use crate::cube::{Cube, then};
use crate::geometry::{N_POSITIONS, REFERENCE_VERTEX, SignedPerm, position_frame};
use crate::moves::normalize_twist;
use crate::symmetry::Symmetry;
use crate::twist::Twist;

/// A state and how it is held: `cube`, then rotated as a whole by `frame`.
///
/// There is one for every way the puzzle can be, and it can be every way there is one for.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Puzzle {
    cube: Cube,
    frame: SignedPerm,
}

/// What is at each position, as bytes like those of a [`Cube`], but the reference piece may
/// be anywhere. Also what a way to move the puzzle does, by what it does to a solved one.
pub(crate) type Pose = [u8; N_POSITIONS];

/// The byte of a [`Cube`] for the piece with rotation `g` from home `h`, now at position `p`.
pub(crate) const fn piece_byte(g: SignedPerm, h: u8, p: u8) -> u8 {
    let o = position_frame(p)
        .inverse()
        .compose(g)
        .compose(position_frame(h));
    let o = A4::from_perm(o.perm()).expect("orientation is an even axis permutation");
    h | o.index() << 4
}

/// The rotation from its home of the piece that byte `b` puts at position `p`.
pub(crate) fn piece_rotation(b: u8, p: u8) -> SignedPerm {
    let perm = A4::new(b >> 4).expect("an orientation").perm();
    // The rotation with this permutation that keeps the reference vertex.
    let flips = |i: &usize| REFERENCE_VERTEX[usize::from(perm[*i])] != REFERENCE_VERTEX[*i];
    let neg = (0..4).filter(flips).fold(0, |m, i| m | 1 << i);
    let o = SignedPerm::new(perm, neg).expect("a permutation");
    position_frame(p)
        .compose(o)
        .compose(position_frame(b & 15).inverse())
}

/// The solved puzzle rotated by `r`.
pub(crate) fn rotated(r: SignedPerm) -> Pose {
    let mut pose = [0; N_POSITIONS];
    for h in 0..N_POSITIONS as u8 {
        let p = r.position(h);
        pose[usize::from(p)] = piece_byte(r, h, p);
    }
    pose
}

impl Default for Puzzle {
    fn default() -> Self {
        Puzzle::SOLVED
    }
}

impl From<Cube> for Puzzle {
    fn from(cube: Cube) -> Puzzle {
        let frame = SignedPerm::IDENTITY;
        Puzzle { cube, frame }
    }
}

impl Puzzle {
    pub const SOLVED: Puzzle = Puzzle {
        cube: Cube::SOLVED,
        frame: SignedPerm::IDENTITY,
    };

    /// The state, however it is held.
    pub const fn cube(&self) -> Cube {
        self.cube
    }

    /// The rotation from where the reference piece is solved to how it is held.
    pub const fn frame(&self) -> SignedPerm {
        self.frame
    }

    /// Whether the puzzle is solved up to a whole-puzzle rotation.
    pub fn is_solved(&self) -> bool {
        self.cube.is_solved()
    }

    /// Applies a physical twist.
    pub fn twist(&mut self, t: Twist) {
        if let Some(m) = normalize_twist(&mut self.frame, t) {
            self.cube = self.cube.apply(m);
        }
    }

    /// This after `twists`.
    pub fn after(mut self, twists: &[Twist]) -> Puzzle {
        twists.iter().for_each(|&t| self.twist(t));
        self
    }

    /// This with the whole puzzle rotated by `r`.
    pub fn rotated(self, r: SignedPerm) -> Puzzle {
        assert!(r.is_rotation());
        Puzzle {
            frame: r.compose(self.frame),
            ..self
        }
    }

    /// The state reached by doing the twists that reach `self`, then those that reach
    /// `next`.
    pub fn then(&self, next: &Puzzle) -> Puzzle {
        Puzzle::from_pose(&then(&self.pose(), &next.pose()))
    }

    /// `self` seen through `s` (a rotation or reflection of 4-space): the state reached by
    /// the twists that reach `self`, each conjugated by `s`.
    pub fn conjugate(&self, s: SignedPerm) -> Puzzle {
        let (cube, turned) = self.cube.conjugate(Symmetry::from_perm(s));
        let frame = s.compose(self.frame).compose(turned.inverse());
        Puzzle { cube, frame }
    }

    pub(crate) fn pose(&self) -> Pose {
        then(&self.cube.bytes(), &rotated(self.frame))
    }

    /// The puzzle with this pose, which must be one that it can have.
    pub(crate) fn from_pose(pose: &Pose) -> Puzzle {
        let p = pose.iter().position(|b| b & 15 == 15).expect("a piece");
        let frame = piece_rotation(pose[p], p as u8);
        let cube = then(pose, &rotated(frame.inverse()));
        Puzzle {
            cube: Cube::from_bytes_unchecked(cube),
            frame,
        }
    }

    /// The rotation from its home of the piece whose home is `h`.
    pub fn piece(&self, h: u8) -> SignedPerm {
        let mut at = (0..N_POSITIONS as u8).zip(self.cube.bytes());
        let (p, b) = at.find(|(_, b)| b & 15 == h).expect("a piece");
        self.frame.compose(piece_rotation(b, p))
    }

    /// [`Puzzle::piece`] of every home.
    pub fn pieces(&self) -> [SignedPerm; N_POSITIONS] {
        let mut pieces = [self.frame; N_POSITIONS];
        for (p, b) in (0..).zip(self.cube.bytes()) {
            let h = usize::from(b & 15);
            pieces[h] = self.frame.compose(piece_rotation(b, p));
        }
        pieces
    }
}
