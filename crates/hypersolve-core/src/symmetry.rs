//! Symmetries of the puzzle: the 384 signed-axis frames (192 of them reflections)
//! acting by conjugation, and inversion.
//!
//! Conjugating a state by a frame `S` gives `S X S⁻¹`, which generally moves the
//! reference piece, so the result is renormalized by a whole-puzzle rotation `V`. The
//! *effective frame* `T = V ∘ S` tells how to map solutions:
//! if twists `P` solve `X`, then `T P T⁻¹` (each twist conjugated by `T`) solve the
//! conjugate, and conversely `T⁻¹ P' T` solve `X`. Only the 24 frames fixing the
//! reference position ([`Symmetry::automorphisms`]) have `V = I`; for those, generators
//! map to generators ([`Symmetry::conjugate_move`]).
//!
//! Inversion maps a state to its inverse. If a generator sequence solves `X`, its
//! inverse ([`invert_sequence`]) solves `X⁻¹`.
//!
//! Distance from solved is invariant under all 768 combinations.

use std::fmt;
use std::sync::LazyLock;

use crate::a4::A4;
use crate::cube::Cube;
use crate::geometry::{N_POSITIONS, SignedPerm, position_frame, position_index, position_vector};
use crate::moves::Move;
use crate::oracle::orientation_rotation;
use crate::twist::Twist;

/// Number of frames.
pub const N_SYMMETRIES: usize = 384;

/// One of the 384 signed-axis frames.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symmetry(u16);

impl fmt::Debug for Symmetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Symmetry({}: {:?})", self.0, self.perm())
    }
}

/// S4 = all axis permutations; indices `0..12` are A4 (same indices as [`A4`]) and
/// `12..24` are the odd permutations `(0 1) ∘ a`.
struct S4 {
    mul: [[u8; 24]; 24],
    inv: [u8; 24],
}

static S4_TABLES: LazyLock<S4> = LazyLock::new(|| {
    let perms: Vec<[u8; 4]> = (0..24)
        .map(|i| {
            let a = A4::new(i % 12).unwrap().perm();
            if i < 12 {
                a
            } else {
                [a[0], a[1], a[2], a[3]].map(|x| [1, 0, 2, 3][x as usize])
            }
        })
        .collect();
    let index = |p: [u8; 4]| perms.iter().position(|&q| q == p).unwrap() as u8;
    let mut mul = [[0; 24]; 24];
    let mut inv = [0; 24];
    for a in 0..24 {
        for b in 0..24 {
            let (pa, pb) = (perms[a], perms[b]);
            mul[a][b] = index(pb.map(|x| pa[x as usize]));
            if mul[a][b] == 0 {
                inv[a] = b as u8;
            }
        }
    }
    S4 { mul, inv }
});

fn s4_index(perm: [u8; 4]) -> u8 {
    match A4::from_perm(perm) {
        Some(a) => a.index(),
        None => {
            // perm = (0 1) ∘ a  =>  a = (0 1) ∘ perm.
            let a = perm.map(|x| [1, 0, 2, 3][x as usize]);
            12 + A4::from_perm(a).unwrap().index()
        }
    }
}

struct SymData {
    perm: SignedPerm,
    /// Position `p` maps to `pos[p]`.
    pos: [u8; N_POSITIONS],
    /// S4 index of `α(p) = c_{σp}⁻¹ ∘ S ∘ c_p`.
    left: [u8; N_POSITIONS],
    /// S4 index of `α(h)⁻¹`.
    right: [u8; N_POSITIONS],
}

static SYMMETRIES: LazyLock<Vec<SymData>> = LazyLock::new(|| {
    SignedPerm::all()
        .iter()
        .map(|&s| {
            let pos: [u8; 16] =
                std::array::from_fn(|p| position_index(s.apply(position_vector(p as u8))));
            let alpha: [u8; 16] = std::array::from_fn(|p| {
                let a = position_frame(pos[p])
                    .inverse()
                    .compose(s)
                    .compose(position_frame(p as u8));
                s4_index(a.perm())
            });
            SymData {
                perm: s,
                pos,
                left: alpha,
                right: alpha.map(|a| S4_TABLES.inv[a as usize]),
            }
        })
        .collect()
});

/// The whole-puzzle rotation that solves the reference piece when it is at position
/// `p` with orientation `o`, as a position action, and as a rotation.
static RENORMALIZE: LazyLock<Vec<[(Cube, SignedPerm); 12]>> = LazyLock::new(|| {
    (0..16u8)
        .map(|p| {
            std::array::from_fn(|o| {
                let g15 = position_frame(p)
                    .compose(orientation_rotation(A4::new(o as u8).unwrap()))
                    .compose(position_frame(15).inverse());
                let w = g15.inverse();
                let mut bytes = [0; 16];
                for src in 0..16u8 {
                    let q = position_index(w.apply(position_vector(src)));
                    let beta = position_frame(q)
                        .inverse()
                        .compose(w)
                        .compose(position_frame(src));
                    bytes[q as usize] = src | A4::from_perm(beta.perm()).unwrap().index() << 4;
                }
                (Cube::from_bytes_unchecked(bytes), w)
            })
        })
        .collect()
});

impl Symmetry {
    pub fn all() -> impl ExactSizeIterator<Item = Symmetry> + Clone {
        (0..N_SYMMETRIES as u16).map(Symmetry)
    }

    pub const fn new(index: u16) -> Option<Symmetry> {
        if (index as usize) < N_SYMMETRIES {
            Some(Symmetry(index))
        } else {
            None
        }
    }

    pub fn from_perm(perm: SignedPerm) -> Symmetry {
        Symmetry(perm.index() as u16)
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    fn data(self) -> &'static SymData {
        &SYMMETRIES[self.index()]
    }

    pub fn perm(self) -> SignedPerm {
        self.data().perm
    }

    pub fn is_rotation(self) -> bool {
        self.perm().is_rotation()
    }

    pub fn inverse(self) -> Symmetry {
        Symmetry::from_perm(self.perm().inverse())
    }

    /// `self ∘ rhs`.
    pub fn compose(self, rhs: Symmetry) -> Symmetry {
        Symmetry::from_perm(self.perm().compose(rhs.perm()))
    }

    /// Whether this frame fixes the reference position LDBO, so conjugation needs no
    /// renormalization and maps generators to generators.
    pub fn is_automorphism(self) -> bool {
        self.data().pos[15] == 15
    }

    /// The 24 frames fixing LDBO (12 rotations, 12 reflections).
    pub fn automorphisms() -> impl Iterator<Item = Symmetry> + Clone {
        Symmetry::all().filter(|s| s.is_automorphism())
    }

    /// The generator `S m S⁻¹`, for automorphisms; `None` otherwise.
    pub fn conjugate_move(self, m: Move) -> Option<Move> {
        if !self.is_automorphism() {
            return None;
        }
        let t = m.twist().conjugated(self.perm());
        Some(
            Move::from_face_rotation(t.face(), t.rotation()).expect("automorphisms fix I, R, U, F"),
        )
    }
}

impl Cube {
    /// The conjugate `S X S⁻¹`, renormalized, and the effective frame `T` that maps
    /// solutions of `self` to solutions of the result (see the module docs).
    pub fn conjugate(&self, s: Symmetry) -> (Cube, SignedPerm) {
        let d = s.data();
        let s4 = &S4_TABLES.mul;
        let src = self.bytes();
        let mut raw = [0u8; 16];
        let mut ref_pos = 0;
        for p in 0..16 {
            let b = src[p];
            let (h, o) = ((b & 15) as usize, (b >> 4) as usize);
            let q = d.pos[p];
            let h2 = d.pos[h];
            let o2 = s4[s4[d.left[p] as usize][o] as usize][d.right[h] as usize];
            debug_assert!(o2 < 12);
            raw[q as usize] = h2 | o2 << 4;
            if h2 == 15 {
                ref_pos = q;
            }
        }
        let (action, w) = &RENORMALIZE[ref_pos as usize][(raw[ref_pos as usize] >> 4) as usize];
        (
            Cube::from_bytes_unchecked(raw).then(action),
            w.compose(d.perm),
        )
    }

    /// The canonical representative of this state's class under all 384 frames and
    /// inversion: the conjugate with the smallest [`Cube::to_u128`].
    ///
    /// This is the brute-force definition (768 conjugations); faster equivalent keys
    /// are a later optimization.
    pub fn canonical(&self) -> Cube {
        let inv = self.inverse();
        Symmetry::all()
            .flat_map(|s| [self.conjugate(s).0, inv.conjugate(s).0])
            .min_by_key(Cube::to_u128)
            .unwrap()
    }

    /// The canonical representative under the 24 automorphisms only (no inversion).
    pub fn canonical_automorphic(&self) -> Cube {
        Symmetry::automorphisms()
            .map(|s| self.conjugate(s).0)
            .min_by_key(Cube::to_u128)
            .unwrap()
    }

    /// All 768 symmetric images (with repetitions when the state is symmetric).
    pub fn symmetric_images(&self) -> impl Iterator<Item = Cube> + '_ {
        let inv = self.inverse();
        Symmetry::all().flat_map(move |s| [self.conjugate(s).0, inv.conjugate(s).0])
    }

    /// Number of distinct states in this state's class (divides 768).
    pub fn orbit_size(&self) -> usize {
        let mut images: Vec<u128> = self.symmetric_images().map(|c| c.to_u128()).collect();
        images.sort_unstable();
        images.dedup();
        images.len()
    }
}

/// Maps twists solving `X` to twists solving the conjugate of `X` with effective
/// frame `frame` (as returned by [`Cube::conjugate`]).
pub fn map_twists(twists: &[Twist], frame: SignedPerm) -> Vec<Twist> {
    twists.iter().map(|t| t.conjugated(frame)).collect()
}

/// Maps twists solving a conjugate (with effective frame `frame`) back to twists
/// solving the original state.
pub fn unmap_twists(twists: &[Twist], frame: SignedPerm) -> Vec<Twist> {
    map_twists(twists, frame.inverse())
}

/// The inverse of a generator sequence: it undoes `moves`.
///
/// If `moves` solves `X` then `invert_sequence(moves)` solves `X⁻¹`.
pub fn invert_sequence(moves: &[Move]) -> Vec<Move> {
    moves.iter().rev().map(|m| m.inverse()).collect()
}
