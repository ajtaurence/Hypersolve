//! The solver's 92 generators and the reduction of physical twists to them.
//!
//! Whole-puzzle rotations are factored out by keeping the reference piece LDBO solved.
//! Every cell twist then equals, up to rotation, a twist of one of the four cells that
//! do not contain LDBO (I, R, U, F), giving 4 × 23 = 92 generators in STM.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::LazyLock;

use crate::cube::Cube;
use crate::generated;
use crate::geometry::{Face, SignedPerm, position_vector};
use crate::oracle::Oracle;
use crate::twist::{Layer, Twist, cell_twists};

/// The cells whose twists are the generators, in move-index order.
pub const MOVE_FACES: [Face; 4] = [Face::I, Face::R, Face::U, Face::F];

/// See [`Move::axis`]; tested against the moves.
const MOVE_AXES: [usize; 4] = [3, 0, 1, 2];

/// Twists per cell.
pub const TWISTS_PER_FACE: usize = 23;

/// Number of generators.
pub const N_MOVES: usize = MOVE_FACES.len() * TWISTS_PER_FACE;

/// One of the 92 generators: a twist of cell I, R, U or F.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Move(u8);

/// Move data that is not needed in hot loops; the hot tables are generated constants
/// in `generated.rs`, checked against this derivation by a test.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))]
struct MoveInfo {
    twist: Twist,
    /// Derived from the oracle; equals `generated::MOVE_BYTES`.
    cube: Cube,
    inverse: Move,
    order: u8,
}

/// The state of each generator, as constants usable in any context.
static MOVE_CUBES: [Cube; N_MOVES] = {
    let mut cubes = [Cube::SOLVED; N_MOVES];
    let mut i = 0;
    while i < N_MOVES {
        cubes[i] = Cube::from_bytes_unchecked(generated::MOVE_BYTES[i]);
        i += 1;
    }
    cubes
};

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
    pub const fn cube(self) -> &'static Cube {
        &MOVE_CUBES[self.0 as usize]
    }

    #[inline]
    pub const fn inverse(self) -> Move {
        Move(generated::MOVE_INVERSE[self.0 as usize])
    }

    /// The order of the twist (2, 3 or 4).
    pub const fn order(self) -> u8 {
        generated::MOVE_ORDER[self.0 as usize]
    }

    /// The bit of a position's index that tells whether this move's cell holds it (or,
    /// for all positions, whether it doesn't).
    pub const fn axis(self) -> usize {
        MOVE_AXES[self.0 as usize / TWISTS_PER_FACE]
    }

    /// The table of all generator states, in index order (for SIMD kernels).
    pub fn cubes() -> &'static [Cube; N_MOVES] {
        &MOVE_CUBES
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
pub(crate) fn normalize_twist(frame: &mut SignedPerm, t: Twist) -> Option<Move> {
    // The twist as seen in the normalized frame.
    let back = frame.inverse();
    let n = back.apply(t.face().vector());
    let rot = back.compose(t.rotation()).compose(*frame);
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
    static TABLE: LazyLock<HashMap<SignedPerm, Vec<Twist>>> = LazyLock::new(|| {
        let singles: Vec<(SignedPerm, Twist)> = [Face::R, Face::U, Face::F, Face::O]
            .into_iter()
            .flat_map(|f| cell_twists(f).iter().map(move |&(r, _)| (f, r)))
            .map(|(f, r)| Twist::new(f, r, Layer::Both).unwrap())
            .map(|t| (t.rotation(), t))
            .collect();
        shortest_rotations(&singles)
    });
    assert!(rot.is_rotation());
    TABLE[&rot].clone()
}

/// The shortest sequence of `steps`, which turn as given, for each rotation they reach: the
/// first in the order of `steps`.
pub(crate) fn shortest_rotations<T: Clone>(
    steps: &[(SignedPerm, T)],
) -> HashMap<SignedPerm, Vec<T>> {
    let mut found = HashMap::from([(SignedPerm::IDENTITY, Vec::new())]);
    let mut queue = VecDeque::from([SignedPerm::IDENTITY]);
    while let Some(r) = queue.pop_front() {
        for (step, name) in steps {
            // Doing the sequence, then the step.
            let next = step.compose(r);
            if !found.contains_key(&next) {
                let mut sequence = found[&r].clone();
                sequence.push(name.clone());
                found.insert(next, sequence);
                queue.push_back(next);
            }
        }
    }
    found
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

/// Renders `generated.rs` from the derivation.
#[cfg(test)]
fn render_generated() -> String {
    let mut out = String::from(
        "//! Generated by `UPDATE_GENERATED=1 cargo test -p hypersolve-core generated` from the\n\
         //! oracle derivation in `moves.rs`. Do not edit.\n\n",
    );
    out.push_str("/// State bytes of each generator.\n#[rustfmt::skip]\npub(crate) const MOVE_BYTES: [[u8; 16]; 92] = [\n");
    for info in MOVES.iter() {
        let bytes: Vec<String> = info
            .cube
            .bytes()
            .iter()
            .map(|b| format!("0x{b:02x}"))
            .collect();
        out.push_str(&format!("    [{}],\n", bytes.join(", ")));
    }
    out.push_str("];\n\n/// Index of each generator's inverse.\n#[rustfmt::skip]\npub(crate) const MOVE_INVERSE: [u8; 92] = [\n");
    for chunk in MOVES.chunks(23) {
        let v: Vec<String> = chunk.iter().map(|m| m.inverse.0.to_string()).collect();
        out.push_str(&format!("    {},\n", v.join(", ")));
    }
    out.push_str("];\n\n/// Order of each generator.\n#[rustfmt::skip]\npub(crate) const MOVE_ORDER: [u8; 92] = [\n");
    for chunk in MOVES.chunks(23) {
        let v: Vec<String> = chunk.iter().map(|m| m.order.to_string()).collect();
        out.push_str(&format!("    {},\n", v.join(", ")));
    }
    out.push_str("];\n");
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn generated_tables_are_current() {
        let text = super::render_generated();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/generated.rs");
        if std::env::var_os("UPDATE_GENERATED").is_some() {
            std::fs::write(path, &text).unwrap();
        }
        let current = std::fs::read_to_string(path).unwrap();
        assert!(
            current == text,
            "src/generated.rs is stale: run `UPDATE_GENERATED=1 cargo test -p hypersolve-core generated`"
        );
    }
}
