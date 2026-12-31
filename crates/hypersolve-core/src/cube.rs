//! The fast puzzle state.

use std::fmt;
use std::str::FromStr;

use crate::a4::{A4, MUL};
use crate::geometry::N_POSITIONS;
use crate::moves::Move;
use crate::puzzle::Pose;
use crate::twist::Twist;

/// A puzzle state, normalized so the reference piece LDBO (position 15) is solved.
///
/// One byte per position: the low nibble is the piece (its home position) and the high
/// nibble is its [`A4`] orientation index. The 16 bytes fit in one 128-bit register.
///
/// A state is also an action: [`Cube::then`] applies another state's permutation and
/// twists, so applying a move is composing with the move's state.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C, align(16))]
pub struct Cube {
    bytes: [u8; N_POSITIONS],
}

impl Default for Cube {
    fn default() -> Self {
        Cube::SOLVED
    }
}

/// Why a [`Cube`] is not a reachable state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidCube {
    BadByte { position: u8 },
    NotAPermutation,
    ReferencePieceMoved,
    OddPermutation,
    TwistedOrientation,
}

impl fmt::Display for InvalidCube {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidCube::BadByte { position } => write!(f, "invalid byte at position {position}"),
            InvalidCube::NotAPermutation => write!(f, "pieces are not a permutation"),
            InvalidCube::ReferencePieceMoved => {
                write!(f, "reference piece LDBO is not solved")
            }
            InvalidCube::OddPermutation => write!(f, "piece permutation is odd"),
            InvalidCube::TwistedOrientation => write!(f, "C3 orientations do not sum to 0"),
        }
    }
}

impl std::error::Error for InvalidCube {}

impl Cube {
    pub const SOLVED: Cube = {
        let mut bytes = [0; N_POSITIONS];
        let mut i = 0;
        while i < N_POSITIONS {
            bytes[i] = i as u8;
            i += 1;
        }
        Cube { bytes }
    };

    /// Wraps raw bytes without checking them.
    pub(crate) const fn from_bytes_unchecked(bytes: [u8; 16]) -> Cube {
        Cube { bytes }
    }

    /// This with byte `b` at position `p`, unchecked.
    pub(crate) const fn with_byte(mut self, p: u8, b: u8) -> Cube {
        self.bytes[p as usize] = b;
        self
    }

    pub(crate) fn from_parts_unchecked(pieces: [u8; 16], orientations: [A4; 16]) -> Cube {
        Cube {
            bytes: std::array::from_fn(|p| pieces[p] | orientations[p].index() << 4),
        }
    }

    /// A state from the piece at each position and its orientation, if it is reachable.
    pub fn from_parts(pieces: [u8; 16], orientations: [A4; 16]) -> Result<Cube, InvalidCube> {
        if pieces.iter().any(|&p| p >= 16) {
            return Err(InvalidCube::NotAPermutation);
        }
        let cube = Cube::from_parts_unchecked(pieces, orientations);
        cube.validate()?;
        Ok(cube)
    }

    /// A state from its raw bytes, if it is reachable.
    pub fn from_bytes(bytes: [u8; 16]) -> Result<Cube, InvalidCube> {
        if let Some(p) = bytes.iter().position(|&b| b >> 4 >= 12) {
            return Err(InvalidCube::BadByte { position: p as u8 });
        }
        let cube = Cube { bytes };
        cube.validate()?;
        Ok(cube)
    }

    pub const fn bytes(&self) -> [u8; 16] {
        self.bytes
    }

    pub const fn to_u128(&self) -> u128 {
        u128::from_le_bytes(self.bytes)
    }

    pub(crate) const fn from_u128_unchecked(v: u128) -> Cube {
        Cube {
            bytes: v.to_le_bytes(),
        }
    }

    /// The piece (home position) at position `p`.
    pub const fn piece_at(&self, p: u8) -> u8 {
        self.bytes[p as usize] & 15
    }

    /// The orientation of the piece at position `p`.
    pub const fn orientation_at(&self, p: u8) -> A4 {
        match A4::new(self.bytes[p as usize] >> 4) {
            Some(a) => a,
            None => panic!("invalid orientation"),
        }
    }

    /// Checks that this is a reachable state.
    pub fn validate(&self) -> Result<(), InvalidCube> {
        let mut seen = 0u16;
        for p in 0..16 {
            seen |= 1 << self.piece_at(p);
        }
        if seen != u16::MAX {
            return Err(InvalidCube::NotAPermutation);
        }
        if self.bytes[15] != 15 {
            return Err(InvalidCube::ReferencePieceMoved);
        }
        if self.permutation_parity() {
            return Err(InvalidCube::OddPermutation);
        }
        let c3: u32 = (0..16)
            .map(|p| u32::from(self.orientation_at(p).c3()))
            .sum();
        if !c3.is_multiple_of(3) {
            return Err(InvalidCube::TwistedOrientation);
        }
        Ok(())
    }

    /// True when the piece permutation is odd.
    pub fn permutation_parity(&self) -> bool {
        let mut odd = false;
        let mut visited = 0u16;
        for start in 0..16u8 {
            if visited >> start & 1 == 1 {
                continue;
            }
            let mut p = start;
            let mut len = 0;
            while visited >> p & 1 == 0 {
                visited |= 1 << p;
                p = self.piece_at(p);
                len += 1;
            }
            odd ^= len % 2 == 0;
        }
        odd
    }

    pub fn is_solved(&self) -> bool {
        *self == Cube::SOLVED
    }

    /// The state reached by doing `self` and then `next`.
    #[inline]
    pub fn then(&self, next: &Cube) -> Cube {
        Cube {
            bytes: then(&self.bytes, &next.bytes),
        }
    }

    /// The state that undoes `self`.
    pub fn inverse(&self) -> Cube {
        Cube {
            bytes: inverse(&self.bytes),
        }
    }

    /// Applies one of the solver's generators.
    #[inline]
    pub fn apply(&self, m: Move) -> Cube {
        self.then(m.cube())
    }

    /// Applies a sequence of generators.
    pub fn apply_all(&self, moves: impl IntoIterator<Item = Move>) -> Cube {
        moves.into_iter().fold(*self, |c, m| c.apply(m))
    }

    /// Applies a physical twist; whole-puzzle rotations do nothing.
    pub fn twist(&self, t: Twist) -> Cube {
        self.twist_all([t])
    }

    /// Applies a sequence of physical twists.
    pub fn twist_all(&self, twists: impl IntoIterator<Item = Twist>) -> Cube {
        let (moves, _) = crate::moves::to_moves(twists);
        self.apply_all(moves)
    }
}

/// [`Cube::then`] for bytes that may have the reference piece anywhere.
#[inline]
pub(crate) fn then(first: &Pose, next: &Pose) -> Pose {
    next.map(|n| THEN_BYTE[usize::from(n >> 4)][usize::from(first[usize::from(n & 15)])])
}

/// [`Cube::inverse`] for bytes that may have the reference piece anywhere.
pub(crate) fn inverse(pose: &Pose) -> Pose {
    let mut bytes = [0; N_POSITIONS];
    for (p, b) in pose.iter().enumerate() {
        let o = A4::new(b >> 4).expect("an orientation").inverse();
        bytes[usize::from(b & 15)] = p as u8 | o.index() << 4;
    }
    bytes
}

/// `THEN_BYTE[o][s]` is byte `s` (piece and orientation) with its orientation
/// left-multiplied by `o`. Sized 16 × 256 so lookups need no bounds checks.
pub(crate) static THEN_BYTE: [[u8; 256]; 16] = {
    let mut t = [[0; 256]; 16];
    let mut o = 0;
    while o < 12 {
        let mut s = 0;
        while s < 256 {
            if s >> 4 < 12 {
                t[o][s] = (s as u8 & 15) | MUL[o][s >> 4] << 4;
            }
            s += 1;
        }
        o += 1;
    }
    t
};

const ORIENTATION_DIGITS: &[u8; 12] = b"0123456789ab";

/// Formats as 15 hex piece digits, a colon, and 15 base-12 orientation digits.
impl fmt::Display for Cube {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for p in 0..15 {
            write!(f, "{:x}", self.piece_at(p))?;
        }
        write!(f, ":")?;
        for p in 0..15 {
            let o = self.orientation_at(p).index();
            write!(f, "{}", ORIENTATION_DIGITS[o as usize] as char)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Cube {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cube({self})")
    }
}

/// Error parsing a [`Cube`] from its string form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseCubeError {
    Syntax,
    Invalid(InvalidCube),
}

impl fmt::Display for ParseCubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseCubeError::Syntax => {
                write!(f, "expected 15 hex digits, ':', and 15 base-12 digits")
            }
            ParseCubeError::Invalid(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ParseCubeError {}

impl FromStr for Cube {
    type Err = ParseCubeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (perm, ori) = s.trim().split_once(':').ok_or(ParseCubeError::Syntax)?;
        if perm.len() != 15 || ori.len() != 15 {
            return Err(ParseCubeError::Syntax);
        }
        let mut bytes = [15u8; 16];
        for (p, (pc, oc)) in perm.chars().zip(ori.chars()).enumerate() {
            let piece = pc.to_digit(16).ok_or(ParseCubeError::Syntax)? as u8;
            let o = ORIENTATION_DIGITS
                .iter()
                .position(|&d| d as char == oc.to_ascii_lowercase())
                .ok_or(ParseCubeError::Syntax)? as u8;
            bytes[p] = piece | o << 4;
        }
        Cube::from_bytes(bytes).map_err(ParseCubeError::Invalid)
    }
}
