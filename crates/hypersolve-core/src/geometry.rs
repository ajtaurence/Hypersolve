//! Geometry of the 2^4: axes, faces, piece positions, and the signed permutation
//! matrices (rotations and reflections of 4-space) that map the hypercube to itself.
//!
//! A symmetry acts on cells ([`SignedPerm::face`]) and positions
//! ([`SignedPerm::position`]) directly.

use std::fmt;
use std::sync::LazyLock;

/// An integer vector in 4-space.
pub type Vec4 = [i8; 4];

/// One of the four coordinate axes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Axis {
    X = 0,
    Y = 1,
    Z = 2,
    W = 3,
}

impl Axis {
    pub const ALL: [Axis; 4] = [Axis::X, Axis::Y, Axis::Z, Axis::W];

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// One of the eight cells ("faces") of the hypercube.
///
/// R/L are ±X, U/D are ±Y, F/B are ±Z and O/I are ±W, so number `2a` is the positive side of
/// axis `a` and `2a + 1` the negative one.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Face {
    R,
    L,
    U,
    D,
    F,
    B,
    O,
    I,
}

impl Face {
    pub const ALL: [Face; 8] = [
        Face::R,
        Face::L,
        Face::U,
        Face::D,
        Face::F,
        Face::B,
        Face::O,
        Face::I,
    ];

    pub const fn axis(self) -> Axis {
        Axis::ALL[self as usize / 2]
    }

    pub const fn is_positive(self) -> bool {
        (self as usize).is_multiple_of(2)
    }

    pub const fn sign(self) -> i8 {
        if self.is_positive() { 1 } else { -1 }
    }

    pub const fn opposite(self) -> Face {
        Face::from_axis(self.axis(), !self.is_positive())
    }

    pub const fn from_axis(axis: Axis, positive: bool) -> Face {
        Face::ALL[2 * axis as usize + !positive as usize]
    }

    /// The outward unit normal of this cell.
    pub const fn vector(self) -> Vec4 {
        let mut v = [0; 4];
        v[self.axis().index()] = self.sign();
        v
    }

    /// The cell across `axis` that position `p` is on.
    pub const fn at(axis: Axis, p: u8) -> Face {
        Face::from_axis(axis, position_vector(p)[axis.index()] > 0)
    }

    /// Whether position `p` is on this cell.
    pub const fn holds(self, p: u8) -> bool {
        Face::at(self.axis(), p) as u8 == self as u8
    }

    pub const fn symbol(self) -> char {
        match self {
            Face::R => 'R',
            Face::L => 'L',
            Face::U => 'U',
            Face::D => 'D',
            Face::F => 'F',
            Face::B => 'B',
            Face::O => 'O',
            Face::I => 'I',
        }
    }

    pub fn from_symbol(c: char) -> Option<Face> {
        Face::ALL.into_iter().find(|f| f.symbol() == c)
    }
}

impl fmt::Display for Face {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.symbol())
    }
}

/// Number of piece positions (vertices of the hypercube).
pub const N_POSITIONS: usize = 16;

/// The vector of position `p`.
///
/// Bits 0–2 of the index are set when x, y, z are negative; bit 3 is set when w is
/// positive. Position 0 is RUFI and position 15 is LDBO, the reference piece that
/// whole-puzzle rotations are normalized against.
pub const fn position_vector(p: u8) -> Vec4 {
    [
        if p & 1 != 0 { -1 } else { 1 },
        if p & 2 != 0 { -1 } else { 1 },
        if p & 4 != 0 { -1 } else { 1 },
        if p & 8 != 0 { 1 } else { -1 },
    ]
}

/// The index of the position with vector `v` (each component must be ±1).
pub const fn position_index(v: Vec4) -> u8 {
    (v[0] < 0) as u8 | ((v[1] < 0) as u8) << 1 | ((v[2] < 0) as u8) << 2 | ((v[3] > 0) as u8) << 3
}

/// The four cells meeting at position `p`, e.g. `"RUFI"` for position 0.
pub fn position_name(p: u8) -> String {
    Axis::ALL.map(|a| Face::at(a, p).symbol()).iter().collect()
}

/// A signed permutation matrix: a symmetry of the hypercube (rotation or reflection).
///
/// It maps basis vector `e_i` to `±e_{perm[i]}`, negative when bit `i` of `neg` is set.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SignedPerm {
    perm: [u8; 4],
    neg: u8,
}

impl fmt::Debug for SignedPerm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let images: Vec<String> = (0..4)
            .map(|i| {
                let (axis, sign) = self.image(i);
                format!(
                    "{}{}",
                    if sign < 0 { '-' } else { '+' },
                    ['x', 'y', 'z', 'w'][axis]
                )
            })
            .collect();
        write!(f, "SignedPerm[{}]", images.join(","))
    }
}

impl SignedPerm {
    pub const IDENTITY: SignedPerm = SignedPerm {
        perm: [0, 1, 2, 3],
        neg: 0,
    };

    /// Swaps the x and y axes (a reflection).
    pub(crate) const SWAP_XY: SignedPerm = SignedPerm {
        perm: [1, 0, 2, 3],
        neg: 0,
    };

    /// Builds from an axis permutation and a sign mask. Returns `None` if `perm` is not a
    /// permutation of `0..4` or `neg` has bits above 3.
    pub const fn new(perm: [u8; 4], neg: u8) -> Option<SignedPerm> {
        let mut seen = 0u8;
        let mut i = 0;
        while i < 4 {
            if perm[i] >= 4 {
                return None;
            }
            seen |= 1 << perm[i];
            i += 1;
        }
        if seen != 0b1111 || neg >= 16 {
            return None;
        }
        Some(SignedPerm { perm, neg })
    }

    /// The reflection that swaps the two cells of `axis`.
    pub const fn reflection(axis: Axis) -> SignedPerm {
        SignedPerm {
            neg: 1 << axis.index(),
            ..SignedPerm::IDENTITY
        }
    }

    /// The diagonal matrix with the given signs.
    const fn diagonal(signs: Vec4) -> SignedPerm {
        let mut neg = 0;
        let mut i = 0;
        while i < 4 {
            if signs[i] < 0 {
                neg |= 1 << i;
            }
            i += 1;
        }
        SignedPerm {
            perm: [0, 1, 2, 3],
            neg,
        }
    }

    /// The axis permutation (`e_i` maps to `±e_{perm[i]}`).
    pub const fn perm(self) -> [u8; 4] {
        self.perm
    }

    /// The sign mask (bit `i` set when `e_i` maps to a negative vector).
    pub const fn neg(self) -> u8 {
        self.neg
    }

    /// The image of `e_i` as (axis index, sign).
    pub const fn image(self, i: usize) -> (usize, i8) {
        (
            self.perm[i] as usize,
            if (self.neg >> i) & 1 == 1 { -1 } else { 1 },
        )
    }

    pub const fn apply(self, v: Vec4) -> Vec4 {
        let mut out = [0; 4];
        let mut i = 0;
        while i < 4 {
            let (axis, sign) = self.image(i);
            out[axis] = sign * v[i];
            i += 1;
        }
        out
    }

    /// The cell that `f` is taken to.
    pub const fn face(self, f: Face) -> Face {
        let (axis, sign) = self.image(f.axis().index());
        Face::from_axis(Axis::ALL[axis], sign == f.sign())
    }

    /// The position that `p` is taken to.
    pub const fn position(self, p: u8) -> u8 {
        position_index(self.apply(position_vector(p)))
    }

    /// The quarter turn in the plane of two cells' axes that takes `from` to `to`. Panics if
    /// they are on the same axis.
    pub const fn quarter_turn(from: Face, to: Face) -> SignedPerm {
        let (a, b) = (from.axis().index(), to.axis().index());
        assert!(a != b);
        let mut perm = [0, 1, 2, 3];
        (perm[a], perm[b]) = (b as u8, a as u8);
        // `to` goes to the opposite of `from`, so one of the two changes sign.
        let neg = if from.sign() == to.sign() {
            1 << b
        } else {
            1 << a
        };
        SignedPerm { perm, neg }
    }

    /// The least rotation that takes `from` to `to`. If they are opposite, it is the half turn
    /// that also reverses the first other axis.
    pub fn turning(from: Face, to: Face) -> SignedPerm {
        if from == to {
            SignedPerm::IDENTITY
        } else if from == to.opposite() {
            let other = if from.axis() == Axis::X {
                Face::U
            } else {
                Face::R
            };
            let quarter = SignedPerm::quarter_turn(from, other);
            quarter.compose(quarter)
        } else {
            SignedPerm::quarter_turn(from, to)
        }
    }

    /// `self ∘ rhs`: apply `rhs` first, then `self`.
    pub const fn compose(self, rhs: SignedPerm) -> SignedPerm {
        let mut perm = [0; 4];
        let mut neg = 0;
        let mut i = 0;
        while i < 4 {
            let mid = rhs.perm[i] as usize;
            perm[i] = self.perm[mid];
            neg |= (((rhs.neg >> i) ^ (self.neg >> mid)) & 1) << i;
            i += 1;
        }
        SignedPerm { perm, neg }
    }

    pub const fn inverse(self) -> SignedPerm {
        let mut perm = [0; 4];
        let mut neg = 0;
        let mut i = 0;
        while i < 4 {
            let j = self.perm[i] as usize;
            perm[j] = i as u8;
            neg |= ((self.neg >> i) & 1) << j;
            i += 1;
        }
        SignedPerm { perm, neg }
    }

    /// The determinant: +1 for rotations, -1 for reflections.
    pub const fn det(self) -> i8 {
        let mut inversions = 0;
        let mut i = 0;
        while i < 4 {
            let mut j = i + 1;
            while j < 4 {
                if self.perm[i] > self.perm[j] {
                    inversions += 1;
                }
                j += 1;
            }
            i += 1;
        }
        if (inversions + self.neg.count_ones()).is_multiple_of(2) {
            1
        } else {
            -1
        }
    }

    pub const fn is_rotation(self) -> bool {
        self.det() == 1
    }

    /// The smallest `k > 0` with `self^k = I`.
    pub fn order(self) -> u8 {
        let mut x = self;
        let mut k = 1;
        while x != SignedPerm::IDENTITY {
            x = x.compose(self);
            k += 1;
        }
        k
    }

    /// A dense index in `0..384`.
    pub const fn index(self) -> usize {
        // Lehmer code of the axis permutation.
        let mut rank = 0;
        let mut i = 0;
        while i < 4 {
            rank *= 4 - i;
            let mut j = i + 1;
            while j < 4 {
                rank += (self.perm[j] < self.perm[i]) as usize;
                j += 1;
            }
            i += 1;
        }
        rank * 16 + self.neg as usize
    }

    /// All 384 symmetries of the hypercube, ordered by [`SignedPerm::index`].
    pub fn all() -> &'static [SignedPerm; 384] {
        static ALL: LazyLock<[SignedPerm; 384]> = LazyLock::new(|| {
            let mut all = [SignedPerm::IDENTITY; 384];
            for a in 0..4u8 {
                for b in 0..4u8 {
                    for c in 0..4u8 {
                        for d in 0..4u8 {
                            for neg in 0..16 {
                                if let Some(s) = SignedPerm::new([a, b, c, d], neg) {
                                    all[s.index()] = s;
                                }
                            }
                        }
                    }
                }
            }
            all
        });
        &ALL
    }

    /// The 192 rotations, in index order.
    pub fn rotations() -> &'static [SignedPerm] {
        static ROTATIONS: LazyLock<Vec<SignedPerm>> = LazyLock::new(|| {
            SignedPerm::all()
                .iter()
                .copied()
                .filter(|s| s.is_rotation())
                .collect()
        });
        &ROTATIONS
    }
}

/// The reference vertex, position 0 (RUFI).
pub(crate) const REFERENCE_VERTEX: Vec4 = position_vector(0);

/// A fixed rotation taking the reference vertex to position `p`.
///
/// It is the diagonal sign flip to `p`, composed with an x/y swap when that flip is
/// a reflection. Piece orientations are measured relative to these frames.
pub(crate) const fn position_frame(p: u8) -> SignedPerm {
    let x = position_vector(p);
    let mut signs = [0; 4];
    let mut i = 0;
    while i < 4 {
        signs[i] = x[i] * REFERENCE_VERTEX[i];
        i += 1;
    }
    let diag = SignedPerm::diagonal(signs);
    if diag.is_rotation() {
        diag
    } else {
        diag.compose(SignedPerm::SWAP_XY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_round_trip() {
        for p in 0..16 {
            assert_eq!(position_index(position_vector(p)), p);
        }
        assert_eq!(position_name(0), "RUFI");
        assert_eq!(position_name(15), "LDBO");
    }

    #[test]
    fn symmetry_counts() {
        assert_eq!(SignedPerm::all().len(), 384);
        assert_eq!(SignedPerm::rotations().len(), 192);
        for (i, s) in SignedPerm::all().iter().enumerate() {
            assert_eq!(s.index(), i);
        }
    }

    #[test]
    fn group_laws() {
        let all = SignedPerm::all();
        for &a in all.iter().step_by(7) {
            assert_eq!(a.compose(a.inverse()), SignedPerm::IDENTITY);
            for &b in all.iter().step_by(11) {
                let v = [1, -2, 3, -4];
                assert_eq!(a.compose(b).apply(v), a.apply(b.apply(v)));
                assert_eq!(a.compose(b).det(), a.det() * b.det());
            }
        }
    }

    #[test]
    fn symmetries_act_on_cells_and_positions() {
        for &s in SignedPerm::all() {
            for f in Face::ALL {
                assert_eq!(s.face(f).vector(), s.apply(f.vector()));
            }
            for p in 0..16 {
                assert_eq!(position_vector(s.position(p)), s.apply(position_vector(p)));
            }
        }
        for (a, b) in Face::ALL
            .into_iter()
            .flat_map(|a| Face::ALL.map(|b| (a, b)))
        {
            let turn = SignedPerm::turning(a, b);
            assert!(turn.is_rotation());
            assert_eq!(turn.face(a), b);
        }
    }

    #[test]
    fn position_frames() {
        for p in 0..16 {
            let c = position_frame(p);
            assert!(c.is_rotation());
            assert_eq!(c.apply(REFERENCE_VERTEX), position_vector(p));
        }
    }
}
