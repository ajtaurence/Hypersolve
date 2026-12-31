//! The solver's 92 generators and the reduction of physical twists to them.
//!
//! Whole-puzzle rotations are factored out by keeping the reference piece LDBO solved.
//! Every cell twist then equals, up to rotation, a twist of one of the four cells that
//! do not contain LDBO (I, R, U, F), giving 4 × 23 = 92 generators in STM.

use std::fmt;

use crate::cube::Cube;
use crate::geometry::{Face, SignedPerm};
use crate::puzzle::piece_byte;
use crate::twist::{N_TURNS, Twist};

/// The cells whose twists are the generators, in move-index order.
pub const MOVE_FACES: [Face; 4] = [Face::I, Face::R, Face::U, Face::F];

/// Number of generators.
pub const N_MOVES: usize = MOVE_FACES.len() * N_TURNS;

/// One of the 92 generators: a twist of cell I, R, U or F.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Move(u8);

/// The state of each generator.
static MOVE_CUBES: [Cube; N_MOVES] = {
    let mut cubes = [Cube::SOLVED; N_MOVES];
    let mut i = 0;
    while i < N_MOVES * 16 {
        let (twist, home) = (Move((i / 16) as u8).twist(), (i % 16) as u8);
        if twist.affects(home) {
            let g = twist.rotation();
            let p = g.position(home);
            cubes[i / 16] = cubes[i / 16].with_byte(p, piece_byte(g, home, p));
        }
        i += 1;
    }
    cubes
};

static MOVE_INVERSE: [Move; N_MOVES] = {
    let mut inverse = [Move(0); N_MOVES];
    let mut i = 0;
    while i < N_MOVES {
        let turn = Move(i as u8).twist().inverse().number();
        inverse[i] = Move((i - i % N_TURNS) as u8 + turn);
        i += 1;
    }
    inverse
};

static MOVE_ORDER: [u8; N_MOVES] = {
    let mut order = [0; N_MOVES];
    let mut i = 0;
    while i < N_MOVES {
        order[i] = Move(i as u8).twist().order();
        i += 1;
    }
    order
};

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
        MOVE_FACES[self.0 as usize / N_TURNS]
    }

    /// The physical twist this generator is.
    pub const fn twist(self) -> Twist {
        Twist::numbered(self.face(), self.0 % N_TURNS as u8)
    }

    /// The generator that is `twist`, if it is one.
    pub fn from_twist(twist: Twist) -> Option<Move> {
        // Those that leave the reference piece alone.
        let cell = MOVE_FACES.iter().position(|&f| f == twist.face())?;
        let own = !twist.is_rotation();
        own.then(|| Move((cell * N_TURNS) as u8 + twist.number()))
    }

    /// The state this generator takes the solved puzzle to.
    #[inline]
    pub const fn cube(self) -> &'static Cube {
        &MOVE_CUBES[self.0 as usize]
    }

    #[inline]
    pub const fn inverse(self) -> Move {
        MOVE_INVERSE[self.0 as usize]
    }

    /// The order of the twist (2, 3 or 4).
    pub const fn order(self) -> u8 {
        MOVE_ORDER[self.0 as usize]
    }

    /// The bit of a position's index that tells whether this move's cell holds it (or,
    /// for all positions, whether it doesn't).
    pub const fn axis(self) -> usize {
        self.face().axis().index()
    }

    /// The table of all generator states, in index order (for SIMD kernels).
    pub fn cubes() -> &'static [Cube; N_MOVES] {
        &MOVE_CUBES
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
pub(crate) fn normalize_twist(frame: &mut SignedPerm, t: Twist) -> Option<Move> {
    // The twist as seen in the normalized frame.
    let seen = t.conjugated(frame.inverse());
    if let Some(m) = Move::from_twist(seen) {
        return Some(m);
    }
    *frame = t.rotation().compose(*frame);
    // Turning a cell with LDBO is turning the whole puzzle, then the opposite cell back.
    (!t.is_rotation()).then(|| {
        let back = seen.across().inverse();
        Move::from_twist(back).expect("one of each two opposite cells")
    })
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

/// The fewest rotations of the whole puzzle that keep some cell in place (none, one or two)
/// and together make `rot`.
pub fn rotation_twists(rot: SignedPerm) -> Vec<Twist> {
    assert!(rot.is_rotation());
    let twists = match Twist::of_puzzle(rot) {
        Some(t) => [Some(t), None],
        None => {
            // One to put R in its place, after one that keeps it there.
            let last = SignedPerm::turning(Face::R, rot.face(Face::R));
            let first = last.inverse().compose(rot);
            [first, last].map(Twist::of_puzzle)
        }
    };
    twists.into_iter().flatten().collect()
}

/// Merges adjacent generators on the same cell and drops ones that cancel.
pub fn simplify(moves: &[Move]) -> Vec<Move> {
    let mut out: Vec<Move> = Vec::with_capacity(moves.len());
    for &m in moves {
        match out.last() {
            Some(&prev) if prev.face() == m.face() => {
                out.pop();
                let rot = m.twist().rotation().compose(prev.twist().rotation());
                out.extend(Twist::of_cell(m.face(), rot).and_then(Move::from_twist));
            }
            _ => out.push(m),
        }
    }
    out
}
