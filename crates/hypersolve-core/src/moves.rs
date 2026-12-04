//! The solver's 92 generators and the reduction of physical twists to them.
//!
//! Whole-puzzle rotations are factored out by keeping the reference piece LDBO solved.
//! Every cell twist then equals, up to rotation, a twist of one of the four cells that
//! do not contain LDBO (I, R, U, F), giving 4 × 23 = 92 generators in STM.

use std::fmt;
use std::sync::LazyLock;

use crate::cube::Cube;
use crate::geometry::{Face, SignedPerm, position_vector};
use crate::oracle::Oracle;
use crate::twist::{Layer, Twist, cell_twists};

/// The cells whose twists are the generators, in move-index order.
pub const MOVE_FACES: [Face; 4] = [Face::I, Face::R, Face::U, Face::F];

/// Twists per cell.
pub const TWISTS_PER_FACE: usize = 23;

/// Number of generators.
pub const N_MOVES: usize = MOVE_FACES.len() * TWISTS_PER_FACE;

/// One of the 92 generators: a twist of cell I, R, U or F.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Move(u8);

#[derive(Debug)]
struct MoveInfo {
    twist: Twist,
    cube: Cube,
    inverse: Move,
    order: u8,
}

static MOVES: LazyLock<Vec<MoveInfo>> = LazyLock::new(|| {
    let mut infos: Vec<MoveInfo> = MOVE_FACES
        .iter()
        .flat_map(|&face| cell_twists(face).iter().map(move |&(rot, _)| (face, rot)))
        .map(|(face, rot)| {
            let twist = Twist::new(face, rot, Layer::This).unwrap();
            let mut oracle = Oracle::SOLVED;
            oracle.twist(twist);
            assert_eq!(oracle.pieces[15], SignedPerm::IDENTITY);
            MoveInfo {
                twist,
                cube: oracle.to_cube(),
                inverse: Move(0),
                order: rot.order(),
            }
        })
        .collect();
    for i in 0..infos.len() {
        let inv = infos[i].twist.inverse();
        let j = infos.iter().position(|m| m.twist == inv).unwrap();
        infos[i].inverse = Move(j as u8);
    }
    infos
});

impl Move {
    /// All generators in index order.
    pub fn all() -> impl ExactSizeIterator<Item = Move> + Clone {
        (0..N_MOVES as u8).map(Move)
    }

    pub const fn new(index: u8) -> Option<Move> {
        if (index as usize) < N_MOVES {
            Some(Move(index))
        } else {
            None
        }
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The cell twisted.
    pub const fn face(self) -> Face {
        MOVE_FACES[self.0 as usize / TWISTS_PER_FACE]
    }

    /// The physical twist this generator is.
    pub fn twist(self) -> Twist {
        MOVES[self.index()].twist
    }

    /// The state this generator takes the solved puzzle to.
    #[inline]
    pub fn cube(self) -> &'static Cube {
        &MOVES[self.index()].cube
    }

    pub fn inverse(self) -> Move {
        MOVES[self.index()].inverse
    }

    /// The order of the twist (2, 3 or 4).
    pub fn order(self) -> u8 {
        MOVES[self.index()].order
    }

    /// The generator twisting cell `face` (one of [`MOVE_FACES`]) by `rot`.
    pub fn from_face_rotation(face: Face, rot: SignedPerm) -> Option<Move> {
        let f = MOVE_FACES.iter().position(|&f| f == face)?;
        let j = cell_twists(face).iter().position(|&(r, _)| r == rot)?;
        Some(Move((f * TWISTS_PER_FACE + j) as u8))
    }
}

impl fmt::Debug for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Move({}: {})", self.0, self.twist())
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.twist())
    }
}

/// Reduces a physical twist to a generator, tracking whole-puzzle rotations.
///
/// `frame` is the rotation of the physical puzzle relative to the normalized state:
/// physical = `frame` applied to normalized. It is updated in place. Returns the
/// generator to apply to the normalized state, or `None` for a whole-puzzle rotation.
pub fn normalize_twist(frame: &mut SignedPerm, t: Twist) -> Option<Move> {
    // The twist as seen in the normalized frame.
    let n = frame.inverse().apply(t.face().vector());
    let rot = frame.conjugate(t.rotation());
    if t.is_rotation() {
        *frame = frame.compose(rot);
        return None;
    }
    let face = Face::from_vector(n).unwrap();
    let ldbo = position_vector(15);
    let touches_ldbo = (0..4).map(|i| n[i] * ldbo[i]).sum::<i8>() > 0;
    if touches_ldbo {
        // Turning this cell = rotating the whole puzzle, then turning the opposite
        // cell back.
        *frame = frame.compose(rot);
        Some(Move::from_face_rotation(face.opposite(), rot.inverse()).unwrap())
    } else {
        Some(Move::from_face_rotation(face, rot).unwrap())
    }
}

/// Reduces physical twists to generators. Returns the generators and the final frame
/// (physical = frame applied to the normalized result).
pub fn to_moves(twists: impl IntoIterator<Item = Twist>) -> (Vec<Move>, SignedPerm) {
    let mut frame = SignedPerm::IDENTITY;
    let moves = twists
        .into_iter()
        .filter_map(|t| normalize_twist(&mut frame, t))
        .collect();
    (moves, frame)
}

/// A shortest sequence of whole-puzzle rotations (`{1-2}` twists) equal to `rot`.
pub fn rotation_twists(rot: SignedPerm) -> Vec<Twist> {
    static TABLE: LazyLock<Vec<(SignedPerm, Vec<Twist>)>> = LazyLock::new(|| {
        let singles: Vec<Twist> = [Face::R, Face::U, Face::F, Face::O]
            .into_iter()
            .flat_map(|f| cell_twists(f).iter().map(move |&(r, _)| (f, r)))
            .map(|(f, r)| Twist::new(f, r, Layer::Both).unwrap())
            .collect();
        let mut table: Vec<(SignedPerm, Vec<Twist>)> = vec![(SignedPerm::IDENTITY, vec![])];
        let mut frontier = table.clone();
        while table.len() < 192 {
            let mut next = Vec::new();
            for (r, seq) in &frontier {
                for t in &singles {
                    // Doing `seq` then `t` rotates by `t ∘ r`.
                    let r2 = t.rotation().compose(*r);
                    if !table.iter().chain(&next).any(|(x, _)| *x == r2) {
                        let mut seq2 = seq.clone();
                        seq2.push(*t);
                        next.push((r2, seq2));
                    }
                }
            }
            table.extend(next.iter().cloned());
            frontier = next;
        }
        table
    });
    assert!(rot.is_rotation());
    TABLE.iter().find(|(r, _)| *r == rot).unwrap().1.clone()
}

/// Merges adjacent generators on the same cell and drops ones that cancel.
pub fn simplify(moves: &[Move]) -> Vec<Move> {
    let mut out: Vec<Move> = Vec::with_capacity(moves.len());
    for &m in moves {
        match out.last() {
            Some(&prev) if prev.face() == m.face() => {
                out.pop();
                let rot = m.twist().rotation().compose(prev.twist().rotation());
                if let Some(merged) = Move::from_face_rotation(m.face(), rot) {
                    out.push(merged);
                }
            }
            _ => out.push(m),
        }
    }
    out
}
