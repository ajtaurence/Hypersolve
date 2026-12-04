//! Geometry of the 2^4: axes, faces, piece positions, and the signed permutation
//! matrices (rotations and reflections of 4-space) that map the hypercube to itself.
//!
//! Everything about twists is derived here from one formula, [`cell_rotation`], so
//! there are no hand-written move tables to get wrong.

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
/// R/L are ±X, U/D are ±Y, F/B are ±Z and O/I are ±W.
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
        match self {
            Face::R | Face::L => Axis::X,
            Face::U | Face::D => Axis::Y,
            Face::F | Face::B => Axis::Z,
            Face::O | Face::I => Axis::W,
        }
    }

    pub const fn is_positive(self) -> bool {
        matches!(self, Face::R | Face::U | Face::F | Face::O)
    }

    pub const fn sign(self) -> i8 {
        if self.is_positive() { 1 } else { -1 }
    }

    pub const fn opposite(self) -> Face {
        Face::from_axis(self.axis(), !self.is_positive())
    }

    pub const fn from_axis(axis: Axis, positive: bool) -> Face {
        match (axis, positive) {
            (Axis::X, true) => Face::R,
            (Axis::X, false) => Face::L,
            (Axis::Y, true) => Face::U,
            (Axis::Y, false) => Face::D,
            (Axis::Z, true) => Face::F,
            (Axis::Z, false) => Face::B,
            (Axis::W, true) => Face::O,
            (Axis::W, false) => Face::I,
        }
    }

    /// The outward unit normal of this cell.
    pub const fn vector(self) -> Vec4 {
        let mut v = [0; 4];
        v[self.axis().index()] = self.sign();
        v
    }

    /// The face whose normal is `v`, if `v` is a signed unit vector.
    pub fn from_vector(v: Vec4) -> Option<Face> {
        Face::ALL.into_iter().find(|f| f.vector() == v)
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
    let v = position_vector(p);
    Axis::ALL
        .into_iter()
        .map(|a| Face::from_axis(a, v[a.index()] > 0).symbol())
        .collect()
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
    pub const SWAP_XY: SignedPerm = SignedPerm {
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

    /// The diagonal matrix with the given signs.
    pub const fn diagonal(signs: Vec4) -> SignedPerm {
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

    /// Conjugate `self⁻¹ ∘ x ∘ self`.
    pub const fn conjugate(self, x: SignedPerm) -> SignedPerm {
        self.inverse().compose(x).compose(self)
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

    /// Builds from the images of the four basis vectors, if they form a signed permutation.
    pub fn from_images(images: [Vec4; 4]) -> Option<SignedPerm> {
        let mut perm = [0; 4];
        let mut neg = 0;
        for (i, image) in images.iter().enumerate() {
            let nonzero: Vec<usize> = (0..4).filter(|&j| image[j] != 0).collect();
            let [j] = nonzero[..] else { return None };
            match image[j] {
                1 => {}
                -1 => neg |= 1 << i,
                _ => return None,
            }
            perm[i] = j as u8;
        }
        SignedPerm::new(perm, neg)
    }

    /// A dense index in `0..384`.
    pub fn index(self) -> usize {
        let p = self.perm;
        // Lehmer code of the axis permutation.
        let mut rank = 0;
        for i in 0..4 {
            let smaller = (i + 1..4).filter(|&j| p[j] < p[i]).count();
            rank = rank * (4 - i) + smaller;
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

fn det4(cols: [[i32; 4]; 4]) -> i32 {
    // Laplace expansion along the first column.
    let minor = |skip_row: usize| -> i32 {
        let rows: Vec<usize> = (0..4).filter(|&r| r != skip_row).collect();
        let m = |r: usize, c: usize| cols[c][rows[r]];
        m(0, 1) * (m(1, 2) * m(2, 3) - m(1, 3) * m(2, 2))
            - m(0, 2) * (m(1, 1) * m(2, 3) - m(1, 3) * m(2, 1))
            + m(0, 3) * (m(1, 1) * m(2, 2) - m(1, 2) * m(2, 1))
    };
    (0..4)
        .map(|r| {
            let sign = if r % 2 == 0 { 1 } else { -1 };
            sign * cols[0][r] * minor(r)
        })
        .sum()
}

/// The clockwise rotation of the cell with normal `face` about the direction `dir`.
///
/// `dir` is the sum of the normals of one, two or three cells adjacent to `face`
/// (a face, edge or corner of the 3D cell), giving a 90°, 180° or 120° twist. Returns
/// `None` if `dir` is zero, has a component along `face`'s axis, or has entries
/// outside `-1..=1`.
///
/// "Clockwise" is with respect to the orientation of the cell's 3-space in which
/// `(b1, b2, b3)` is right-handed when `det(b1, b2, b3, n) = -1`. This matches the
/// conventions of hypercubing.xyz notation (e.g. `RU` turns +w towards +z).
pub fn cell_rotation(face: Face, dir: Vec4) -> Option<SignedPerm> {
    let axis = face.axis().index();
    if dir[axis] != 0 || dir.iter().any(|&x| !(-1..=1).contains(&x)) {
        return None;
    }
    let d: [i32; 4] = dir.map(i32::from);
    let n: [i32; 4] = face.vector().map(i32::from);
    let k: i32 = d.iter().map(|x| x * x).sum();
    if k == 0 {
        return None;
    }
    let unit = |i: usize| {
        let mut e = [0; 4];
        e[i] = 1;
        e
    };
    let images = std::array::from_fn(|j| {
        if j == axis {
            return unit(j).map(|x| x as i8);
        }
        let v = unit(j);
        let dv: i32 = (0..4).map(|i| d[i] * v[i]).sum();
        // Cross product within the cell's oriented 3-space.
        let cross: [i32; 4] = std::array::from_fn(|i| -det4([d, v, unit(i), n]));
        let image: [i32; 4] = std::array::from_fn(|i| match k {
            1 => dv * d[i] - cross[i],
            2 => dv * d[i] - v[i],
            3 => {
                let twice = dv * d[i] - v[i] - cross[i];
                debug_assert!(twice % 2 == 0);
                twice / 2
            }
            _ => unreachable!(),
        });
        image.map(|x| x as i8)
    });
    let rot = SignedPerm::from_images(images).expect("cell rotation is a signed permutation");
    debug_assert!(rot.is_rotation());
    Some(rot)
}

/// The reference vertex, position 0 (RUFI).
pub const REFERENCE_VERTEX: Vec4 = position_vector(0);

/// A fixed rotation taking the reference vertex to position `p`.
///
/// It is the diagonal sign flip to `p`, composed with an x/y swap when that flip is
/// a reflection. Piece orientations are measured relative to these frames.
pub const fn position_frame(p: u8) -> SignedPerm {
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
    fn cell_rotations_fix_their_cell() {
        for face in Face::ALL {
            let mut distinct = std::collections::HashSet::new();
            for dir in all_dirs() {
                if let Some(r) = cell_rotation(face, dir) {
                    assert!(r.is_rotation());
                    assert_eq!(r.apply(face.vector()), face.vector());
                    let k: i32 = dir.iter().map(|&x| i32::from(x * x)).sum();
                    assert_eq!(r.order(), [0, 4, 2, 3][k as usize]);
                    assert_eq!(r.apply(dir), dir);
                    distinct.insert(r);
                }
            }
            // 6 quarter turns, 6 edge half turns, 8 corner turns.
            assert_eq!(distinct.len(), 20);
        }
    }

    /// `RU` turns +w to +z (the convention of the previous implementation and of
    /// hypercubing.xyz notation).
    #[test]
    fn quarter_turn_direction() {
        let ru = cell_rotation(Face::R, Face::U.vector()).unwrap();
        assert_eq!(ru.apply(Face::O.vector()), Face::F.vector());
        assert_eq!(ru.apply(Face::F.vector()), Face::I.vector());
        let ou = cell_rotation(Face::O, Face::U.vector()).unwrap();
        assert_eq!(ou.apply(Face::F.vector()), Face::R.vector());
    }

    /// Corner and edge twists agree with composing quarter turns the way the previous
    /// implementation defined them (e.g. `RUFO` = `RO` then `RU`).
    #[test]
    fn corner_and_edge_turns_match_quarter_turns() {
        let q = |f: Face, g: Face| cell_rotation(f, g.vector()).unwrap();
        let add = |a: Vec4, b: Vec4| std::array::from_fn(|i| a[i] + b[i]);
        let ufo = add(add(Face::U.vector(), Face::F.vector()), Face::O.vector());
        assert_eq!(
            cell_rotation(Face::R, ufo).unwrap(),
            q(Face::R, Face::U).compose(q(Face::R, Face::O))
        );
        let uf = add(Face::U.vector(), Face::F.vector());
        let ru = q(Face::R, Face::U);
        assert_eq!(
            cell_rotation(Face::R, uf).unwrap(),
            ru.compose(ru).compose(q(Face::R, Face::O))
        );
    }

    #[test]
    fn position_frames() {
        for p in 0..16 {
            let c = position_frame(p);
            assert!(c.is_rotation());
            assert_eq!(c.apply(REFERENCE_VERTEX), position_vector(p));
        }
    }

    pub(crate) fn all_dirs() -> impl Iterator<Item = Vec4> {
        (0..81).map(|mut i| {
            std::array::from_fn(|_| {
                let x = (i % 3) as i8 - 1;
                i /= 3;
                x
            })
        })
    }
}
