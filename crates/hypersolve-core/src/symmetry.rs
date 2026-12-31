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
use crate::cube::{Cube, then};
use crate::geometry::{N_POSITIONS, SignedPerm, position_frame};
use crate::moves::Move;
use crate::puzzle::{Pose, piece_byte, piece_rotation, rotated};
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

/// A permutation of the axes.
type Perm = [u8; 4];

/// See [`PERMS`] and [`HashTables`].
const TAU: Perm = [1, 0, 2, 3];

fn compose(a: Perm, b: Perm) -> Perm {
    b.map(|x| a[usize::from(x)])
}

/// All axis permutations, `k ∘ s` at `4 s + k` for the members `k` of K4 and `s` of S3, so
/// that those of [`A4`] come first with the same indices. The odd members of S3 are those that
/// keep the axis that its C3 keeps.
static PERMS: LazyLock<Vec<Perm>> = LazyLock::new(|| {
    let even = A4::ALL.map(A4::perm);
    let kept = (0..4).find(|&i| even[4][i] == i as u8).unwrap();
    let odd = even.iter().map(|&a| compose(TAU, a));
    let odd = odd.filter(|p| p[kept] == kept as u8);
    let s3 = even.iter().copied().step_by(4).chain(odd);
    s3.flat_map(|s| (0..4).map(move |k| compose(even[k], s)))
        .collect()
});

/// The index of `p` in [`PERMS`].
fn perm_index(p: Perm) -> u8 {
    PERMS.iter().position(|&q| q == p).unwrap() as u8
}

/// The product of two [`PERMS`], by index.
static PERM_MUL: LazyLock<[[u8; 24]; 24]> = LazyLock::new(|| {
    std::array::from_fn(|a| std::array::from_fn(|b| perm_index(compose(PERMS[a], PERMS[b]))))
});

struct SymData {
    perm: SignedPerm,
    /// Position `p` maps to `pos[p]`.
    pos: [u8; N_POSITIONS],
    /// Index in [`PERMS`] of `α(p) = c_{σp}⁻¹ ∘ S ∘ c_p`.
    left: [u8; N_POSITIONS],
    /// Index of `α(h)⁻¹`.
    right: [u8; N_POSITIONS],
}

/// The 24 frames that take position `p` to that of the reference piece, one for each axis
/// permutation, in index order.
fn frames_to_reference(p: u8) -> impl Iterator<Item = Symmetry> + Clone {
    (0..N_SYMMETRIES as u16).step_by(16).map(move |f| {
        // Changing the sign of an axis first takes positions to those across it.
        let now = SignedPerm::all()[usize::from(f)].inverse().position(15);
        Symmetry(f + u16::from(now ^ p))
    })
}

static SYMMETRIES: LazyLock<Vec<SymData>> = LazyLock::new(|| {
    SignedPerm::all()
        .iter()
        .map(|&s| {
            let pos: [u8; 16] = std::array::from_fn(|p| s.position(p as u8));
            let alpha: [SignedPerm; 16] = std::array::from_fn(|p| {
                position_frame(pos[p])
                    .inverse()
                    .compose(s)
                    .compose(position_frame(p as u8))
            });
            SymData {
                perm: s,
                pos,
                left: alpha.map(|a| perm_index(a.perm())),
                right: alpha.map(|a| perm_index(a.inverse().perm())),
            }
        })
        .collect()
});

/// The whole-puzzle rotation that solves the reference piece when it is at position
/// `p` with orientation `o`, as a position action, and as a rotation.
static RENORMALIZE: LazyLock<Vec<[(Pose, SignedPerm); 12]>> = LazyLock::new(|| {
    (0..16u8)
        .map(|p| {
            std::array::from_fn(|o| {
                let w = piece_rotation(15 | (o as u8) << 4, p).inverse();
                (rotated(w), w)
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
        frames_to_reference(15)
    }

    /// The generator `S m S⁻¹`, for automorphisms; `None` otherwise.
    pub fn conjugate_move(self, m: Move) -> Option<Move> {
        if !self.is_automorphism() {
            return None;
        }
        Move::from_twist(m.twist().conjugated(self.perm()))
    }
}

impl Cube {
    /// The conjugate `S X S⁻¹`, renormalized, and the effective frame `T` that maps
    /// solutions of `self` to solutions of the result (see the module docs).
    pub fn conjugate(&self, s: Symmetry) -> (Cube, SignedPerm) {
        let d = s.data();
        let mul = &*PERM_MUL;
        let src = self.bytes();
        let mut raw = [0u8; 16];
        let mut ref_pos = 0;
        for p in 0..16 {
            let b = src[p];
            let (h, o) = ((b & 15) as usize, (b >> 4) as usize);
            let q = d.pos[p];
            let h2 = d.pos[h];
            let o2 = mul[mul[d.left[p] as usize][o] as usize][d.right[h] as usize];
            debug_assert!(o2 < 12);
            raw[q as usize] = h2 | o2 << 4;
            if h2 == 15 {
                ref_pos = q;
            }
        }
        let (action, w) = &RENORMALIZE[ref_pos as usize][(raw[ref_pos as usize] >> 4) as usize];
        (
            Cube::from_bytes_unchecked(then(&raw, action)),
            w.compose(d.perm),
        )
    }

    /// The canonical representative of this state's class under all 384 frames and
    /// inversion: the conjugate with the smallest [`Cube::to_u128`].
    ///
    /// This is the brute-force definition (768 conjugations). [`Cube::class_hash`] is a
    /// much faster way to compare classes.
    pub fn canonical(&self) -> Cube {
        let inv = self.inverse();
        Symmetry::all()
            .flat_map(|s| [self.conjugate(s).0, inv.conjugate(s).0])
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

#[cfg(target_arch = "x86_64")]
mod x86;

// Fast class representatives.
//
// A frame `S` with `S(h) = 15` (pivot `h`) views the puzzle from piece `h`; the 384
// frames are 16 pivots times the 24 axis permutations. Instead of computing all 768
// images, [`Cube::representative`] ranks the 32 pivots (16 for the state, 16 for its
// inverse) by invariants of how the pivot piece sits relative to its opposite piece
// and its four neighbors, then orders the neighbors to fix the axis permutation.
// Only the images under the few frames that survive are computed. Every choice is
// made from class invariants, so the minimum image is the same for every member of
// the class.

/// Tables for [`Cube::representative`].
struct KeyTables {
    /// The 24 frames with pivot `h`.
    pivot: [[u16; 24]; 16],
    /// For each frame with pivot `h`, `j` such that neighbor `h ^ (1 << i)` goes to
    /// label `15 ^ (1 << j)`, packed two bits per `i`.
    slots: [u8; N_SYMMETRIES],
    /// The frame with pivot `h` and the given packed slots.
    by_slots: [[u16; 256]; 16],
    /// Pair codes of a piece and its opposite, by [`opposite_index`] (9 KB).
    opposite: Box<[u8]>,
    /// Pair codes of a piece and a neighbor, by [`neighbor_index`] (36 KB).
    neighbor: Box<[u8]>,
}

/// The pair code of pieces `a` and `b` by their positions and orientations: over the frames
/// with pivot `a`, the smallest `(label, position, orientation)` of `b` in the image. The
/// label is always the same (0 for the opposite piece, 7 for a neighbor), so this is only
/// `position << 4 | orientation`.
fn pair_code(a: u8, b: u8) -> impl Fn((u8, u8), (u8, u8)) -> u8 {
    let frames = frames_to_reference(a).map(|s| (s.perm().position(b), s.perm()));
    let label = frames.clone().map(|(l, _)| l).min().expect("24 frames");
    let frames: Vec<_> = frames.filter(|f| f.0 == label).map(|f| f.1).collect();
    move |(pa, oa), (pb, ob)| {
        // How `b` is turned once the whole puzzle is, so that `a` is solved.
        let turned = piece_rotation(a | oa << 4, pa)
            .inverse()
            .compose(piece_rotation(b | ob << 4, pb));
        let codes = frames.iter().map(|&s| {
            let g = s.compose(turned).compose(s.inverse());
            let p = g.position(label);
            p << 4 | piece_byte(g, label, p) >> 4
        });
        codes.min().expect("some have the smallest label")
    }
}

// The pair codes depend on the pieces' homes and positions only through the parities
// of `a` and `pa` and the difference `pa ^ pb` (checked by test).

#[inline(always)]
fn parities(a: u8, pa: u8) -> usize {
    ((a.count_ones() & 1) << 1 | (pa.count_ones() & 1)) as usize
}

/// Index into [`KeyTables::opposite`] for piece `a` and its opposite `a ^ 15`.
#[inline(always)]
fn opposite_index(a: u8, pa: u8, oa: u8, pb: u8, ob: u8) -> usize {
    (parities(a, pa) << 4 | usize::from(pa ^ pb)) * 144 + usize::from(oa) * 12 + usize::from(ob)
}

/// Index into [`KeyTables::neighbor`] for piece `a` and its neighbor `a ^ 1 << axis`.
#[inline(always)]
fn neighbor_index(a: u8, pa: u8, oa: u8, axis: usize, pb: u8, ob: u8) -> usize {
    (parities(a, pa) << 6 | axis << 4 | usize::from(pa ^ pb)) * 144
        + usize::from(oa) * 12
        + usize::from(ob)
}

static KEY_TABLES: LazyLock<KeyTables> = LazyLock::new(|| {
    let mut pivot = [[0u16; 24]; 16];
    let mut slots = [0u8; N_SYMMETRIES];
    let mut by_slots = [[u16::MAX; 256]; 16];
    for h in 0..16 {
        for (pivot, s) in pivot[h].iter_mut().zip(frames_to_reference(h as u8)) {
            // The neighbor across an axis goes across where that axis goes.
            let packed = (0..4).fold(0, |packed, i| packed | s.perm().perm()[i] << (2 * i));
            *pivot = s.0;
            slots[s.index()] = packed;
            by_slots[h][usize::from(packed)] = s.0;
        }
    }
    // Three bytes of padding, for 32-bit gathers.
    let mut opposite = vec![0; 4 * 16 * 144 + 3];
    let mut neighbor = vec![0; 4 * 4 * 16 * 144 + 3];
    for a in [15, 14] {
        let of_opposite = pair_code(a, a ^ 15);
        let of_neighbor: [_; 4] = std::array::from_fn(|axis| pair_code(a, a ^ 1 << axis));
        for i in 0..2 * 15 * 144u16 {
            let (pa, m, oa, ob) = (14 + i / 2160, 1 + i / 144 % 15, i / 12 % 12, i % 12);
            let [pa, pb, oa, ob] = [pa, pa ^ m, oa, ob].map(|x| x as u8);
            opposite[opposite_index(a, pa, oa, pb, ob)] = of_opposite((pa, oa), (pb, ob));
            for (axis, code) in of_neighbor.iter().enumerate() {
                neighbor[neighbor_index(a, pa, oa, axis, pb, ob)] = code((pa, oa), (pb, ob));
            }
        }
    }
    KeyTables {
        pivot,
        slots,
        by_slots,
        opposite: opposite.into_boxed_slice(),
        neighbor: neighbor.into_boxed_slice(),
    }
});

/// Piece positions and orientations for the class key (see [`Cube::poses`]).
struct Poses {
    place: [[u8; 16]; 2],
    ori: [[u8; 16]; 2],
}

impl Poses {
    /// The pivots (bit `16 z + a`) whose opposite piece sits best.
    fn best_opposites(&self) -> u32 {
        let t = &*KEY_TABLES;
        let mut best = u8::MAX;
        let mut pivots = 0u32;
        for z in 0..2 {
            for h in 0..16u8 {
                let (p, o) = (&self.place[z], &self.ori[z]);
                let a = usize::from(h);
                let c = t.opposite[opposite_index(h, p[a], o[a], p[a ^ 15], o[a ^ 15])];
                if c < best {
                    best = c;
                    pivots = 0;
                }
                if c == best {
                    pivots |= 1 << (16 * z + a);
                }
            }
        }
        pivots
    }

    /// The codes of pivot `i` (`16 z + a`) and its four neighbors.
    fn neighbor_codes(&self, i: usize) -> [u8; 4] {
        let t = &*KEY_TABLES;
        let (p, o) = (&self.place[i >> 4], &self.ori[i >> 4]);
        let a = i & 15;
        std::array::from_fn(|axis| {
            let b = a ^ 1 << axis;
            t.neighbor[neighbor_index(a as u8, p[a], o[a], axis, p[b], o[b])]
        })
    }
}

impl Cube {
    /// A representative of this state's class under all 384 frames and inversion:
    /// two states get the same representative exactly when they are in the same class.
    ///
    /// It picks the frames from class invariants, so it computes only a few images
    /// instead of 768 (about 0.2 µs against 26 µs for [`Cube::canonical`], which
    /// picks a different representative). Uses AVX-512 with VBMI when the CPU has it
    /// and the kernel tier allows it ([`crate::kernels::level`]).
    #[inline]
    pub fn representative(&self) -> Cube {
        #[cfg(target_arch = "x86_64")]
        if let Some(t) = x86::Tables::get() {
            // SAFETY: the tables exist only if the CPU has the features.
            return unsafe { x86::representative(self, t) };
        }
        self.representative_scalar()
    }

    /// [`Cube::representative`] without SIMD (the same result).
    pub fn representative_scalar(&self) -> Cube {
        let poses = self.poses();
        let pivots = poses.best_opposites();
        self.finish_representative(
            pivots,
            |_, i| poses.neighbor_codes(i),
            |z, f| z.conjugate(Symmetry(f)).0.to_u128(),
        )
    }

    /// A hash that is the same for every member of the state's class (all 384 frames and
    /// inversion), several times faster than hashing [`Cube::representative`]. Different
    /// classes can share a hash more often than chance would have it, but rarely.
    ///
    /// It combines, over every piece of the state and of its inverse, how the piece sits
    /// relative to its four neighbors.
    #[inline]
    pub fn class_hash(&self) -> u64 {
        #[cfg(target_arch = "x86_64")]
        if x86::Tables::get().is_some() {
            // SAFETY: the tables exist only if the CPU has the features.
            return unsafe { x86::hashes::<1, false>(self, [u64::MAX]) }[0];
        }
        self.class_hash_scalar()
    }

    /// A hash that ignores a twist of one cell: it is the same for `self` and for
    /// `self.apply(m)` for every move `m` with this [`Move::axis`](crate::Move::axis),
    /// and for the images of all of these under the 384 frames (with the axis the cell
    /// goes to). It isn't the same for inverses, which undo the twist first.
    ///
    /// It combines, over the pieces, how each sits relative to the three next to it that
    /// the twist doesn't move it away from. Unlike [`Cube::class_hash`] that says little
    /// about how the two halves of the puzzle sit relative to each other, but different
    /// states still rarely share a hash.
    #[inline]
    pub fn cell_hash(&self, axis: usize) -> u64 {
        self.cell_hashes([axis])[0]
    }

    /// [`Cube::cell_hash`] for several axes, in much less time than one by one.
    #[inline]
    pub fn cell_hashes<const N: usize>(&self, axes: [usize; N]) -> [u64; N] {
        debug_assert!(axes.iter().all(|&a| a < 4));
        #[cfg(target_arch = "x86_64")]
        if x86::Tables::get().is_some() {
            // SAFETY: the tables exist only if the CPU has the features.
            return unsafe {
                x86::hashes::<N, true>(self, axes.map(|a| !(0x1111_1111_1111_1111 << a)))
            };
        }
        axes.map(|a| self.hash_scalar(Some(a)))
    }

    /// [`Cube::class_hash`] without SIMD (the same result).
    pub(crate) fn class_hash_scalar(&self) -> u64 {
        self.hash_scalar(None)
    }

    /// [`Cube::class_hash`], or [`Cube::cell_hash`] for an axis.
    fn hash_scalar(&self, cut: Option<usize>) -> u64 {
        let t = &*HASH_TABLES;
        let poses = self.poses();
        let mut sum = [0u32; 2];
        for z in usize::from(cut.is_some())..2 {
            let (place, ori) = (&poses.place[z], &poses.ori[z]);
            let frame = |h: usize| t.frame(h as u8, place[h], ori[h]);
            for a in 0..16 {
                let (mut linear, mut square) = (0u32, 0u32);
                for axis in 0..4 {
                    let b = a ^ 1 << axis;
                    // In the inverse the pivots are positions.
                    if cut == Some(axis) {
                        continue;
                    }
                    let v = u32::from(t.pair(axis, frame(a), frame(b), place[a] ^ place[b]));
                    linear += v;
                    square += v * v;
                }
                let mut h = (square << 10 ^ linear).wrapping_mul(MIX[0]);
                h ^= h >> 15;
                for (m, s) in MIX[1..].iter().zip(&mut sum) {
                    h = h.wrapping_mul(*m);
                    h ^= h >> 14;
                    *s = s.wrapping_add(h);
                }
            }
        }
        finish_hash(sum[0], sum[1])
    }

    /// Where each piece is and its orientation, in the state (z = 0) and in its
    /// inverse (z = 1), which has piece `p` at `h` when the state has `h` at `p`.
    fn poses(&self) -> Poses {
        let mut place = [[0u8; 16]; 2];
        let mut ori = [[0u8; 16]; 2];
        for (p, &b) in self.bytes().iter().enumerate() {
            let (h, o) = (usize::from(b & 15), b >> 4);
            place[0][h] = p as u8;
            ori[0][h] = o;
            place[1][p] = h as u8;
            ori[1][p] = crate::a4::INV[usize::from(o)];
        }
        Poses { place, ori }
    }

    /// The rest of the selection, from the pivots whose opposite piece sits best
    /// (bit `16 z + a`). `codes(k, i)` gives the neighbor codes of the `k`-th of
    /// those pivots, `i`; `image(z, f)` gives the image of `z` under frame `f`.
    #[inline(always)]
    fn finish_representative(
        &self,
        mut pivots: u32,
        mut neighbor_codes: impl FnMut(usize, usize) -> [u8; 4],
        mut image: impl FnMut(&Cube, u16) -> u128,
    ) -> Cube {
        let t = &*KEY_TABLES;
        // Of the pivots, the ones whose sorted neighbor codes are smallest.
        let mut best = [u8::MAX; 4];
        let mut chosen = [(0u8, [0u8; 4]); 32];
        let mut n = 0;
        let mut k = 0;
        while pivots != 0 {
            let i = pivots.trailing_zeros() as usize;
            pivots &= pivots - 1;
            let codes = neighbor_codes(k, i);
            k += 1;
            let sorted = sort4(codes);
            if sorted < best {
                best = sorted;
                n = 0;
            }
            if sorted == best {
                chosen[n] = (i as u8, codes);
                n += 1;
            }
        }

        // Frames sending the neighbors to labels in sorted order; the smallest image.
        let distinct = best[0] < best[1] && best[1] < best[2] && best[2] < best[3];
        let mut inverse = None;
        let mut key = u128::MAX;
        for &(i, codes) in &chosen[..n] {
            let h = usize::from(i & 15);
            let z = if i < 16 {
                *self
            } else {
                *inverse.get_or_insert_with(|| self.inverse())
            };
            if distinct {
                let mut packed = 0;
                for (k, c) in codes.iter().enumerate() {
                    let j = best.iter().position(|b| b == c).unwrap();
                    packed |= j << (2 * k);
                }
                key = key.min(image(&z, t.by_slots[h][packed]));
            } else {
                for &f in &t.pivot[h] {
                    let s = t.slots[usize::from(f)];
                    if (0..4).all(|k| codes[k] == best[usize::from(s >> (2 * k)) & 3]) {
                        key = key.min(image(&z, f));
                    }
                }
            }
        }
        Cube::from_u128_unchecked(key)
    }
}

/// Tables for [`Cube::class_hash`].
///
/// A piece's *frame* is a permutation of the axes: its orientation, with the
/// transposition [`TAU`] before it if its home is odd and after it if its position is.
/// Changing the frame of reference for homes or for positions multiplies all frames on
/// one side. So for neighbors `a` and `b` (homes differing in `axis`) with frames `A`
/// and `B`, what every symmetry preserves is the triple of `axis`, `A⁻¹` of the
/// difference of their positions, and `A⁻¹ B`, up to renaming the axes. There are 39
/// such triples; tested against [`pair_code`].
///
/// Permutations are written as their indices in [`PERMS`], `4 s + k`.
struct HashTables {
    /// The frame, by `position odd << 5 | home odd << 4 | orientation`.
    frame: [u8; 64],
    inverse: [u8; 64],
    /// `k` part of `s k s⁻¹`, by `4 s + k`, and `4 (s₁ s₂)`, by `8 s₁ + s₂`: with
    /// `(k₁ s₁)(k₂ s₂) = (k₁ ⊕ s₁ k₂ s₁⁻¹)(s₁ s₂)`, these give products.
    act: [u8; 64],
    s3mul: [u8; 64],
    /// By `axis << 5 | r`: a renaming of the axes that brings `(axis, r)` to a standard
    /// form, with the number of that form `<< 5`.
    standard: [u8; 128],
    /// Permutations of the low and high two bits of a difference, by `p << 2 | bits`.
    low: [u8; 128],
    high: [u8; 128],
    /// The value of a triple, by `form << 4 | difference`: below 128.
    value: [u8; 128],
}

impl HashTables {
    #[inline(always)]
    fn frame(&self, home: u8, position: u8, orientation: u8) -> u8 {
        let odd = |x: u8| usize::from(x.count_ones() as u8 & 1);
        self.frame[odd(position) << 5 | odd(home) << 4 | usize::from(orientation)]
    }

    #[inline(always)]
    fn mul(&self, x: u8, y: u8) -> u8 {
        let k = (x & 3) ^ self.act[usize::from((x & 0x1c) | (y & 3))];
        self.s3mul[usize::from((x & 0x1c) << 1 | y >> 2)] | k
    }

    /// The value for neighbors along `axis` with frames `a` and `b`, whose positions
    /// differ by `d`.
    #[inline(always)]
    fn pair(&self, axis: usize, a: u8, b: u8, d: u8) -> u8 {
        let ai = self.inverse[usize::from(a)];
        let standard = self.standard[axis << 5 | usize::from(self.mul(ai, b))];
        let p = usize::from(self.mul(standard & 31, ai));
        let u = self.low[p << 2 | usize::from(d & 3)] ^ self.high[p << 2 | usize::from(d >> 2)];
        self.value[usize::from(standard >> 5 << 4 | u)]
    }
}

static HASH_TABLES: LazyLock<HashTables> = LazyLock::new(|| {
    let invert = |a: Perm| {
        let mut r = [0; 4];
        for (i, &x) in a.iter().enumerate() {
            r[usize::from(x)] = i as u8;
        }
        r
    };
    let apply = |p: Perm, d: u8| (0..4).fold(0, |r, i| r | (d >> i & 1) << p[i]);
    let (perms, code) = (&*PERMS, perm_index);
    let k4 = &perms[..4];
    let s3: Vec<Perm> = perms.iter().copied().step_by(4).collect();

    let mut t = HashTables {
        frame: [0; 64],
        inverse: [0; 64],
        act: [0; 64],
        s3mul: [0; 64],
        standard: [0; 128],
        low: [0; 128],
        high: [0; 128],
        value: [0; 128],
    };
    for (i, frame) in t.frame.iter_mut().enumerate() {
        if let Some(o) = A4::new(i as u8 & 15) {
            let mut p = o.perm();
            if i >> 5 == 1 {
                p = compose(TAU, p);
            }
            if i >> 4 & 1 == 1 {
                p = compose(p, TAU);
            }
            *frame = code(p);
        }
    }
    for (i, &p) in perms.iter().enumerate() {
        t.inverse[i] = code(invert(p));
        for d in 0..4 {
            t.low[i << 2 | d] = apply(p, d as u8);
            t.high[i << 2 | d] = apply(p, (d << 2) as u8);
        }
    }
    for (i, &s) in s3.iter().enumerate() {
        for (j, &k) in k4.iter().enumerate() {
            t.act[4 * i + j] = code(compose(compose(s, k), invert(s)));
        }
        for (j, &u) in s3.iter().enumerate() {
            t.s3mul[8 * i + j] = code(compose(s, u));
        }
    }
    // The least pair of the axis and `r` over all renamings is the standard form.
    let rename = |g: Perm, axis: usize, r: Perm| (g[axis], compose(compose(g, r), invert(g)));
    let mut forms: Vec<(u8, Perm)> = Vec::new();
    for axis in 0..4 {
        for (i, &r) in perms.iter().enumerate() {
            let g = *perms.iter().min_by_key(|&&g| rename(g, axis, r)).unwrap();
            let form = rename(g, axis, r);
            let n = forms.iter().position(|&f| f == form).unwrap_or_else(|| {
                forms.push(form);
                forms.len() - 1
            });
            t.standard[axis << 5 | i] = (n << 5) as u8 | code(g);
        }
    }
    // Then the least difference over the renamings that keep the form.
    let mut classes: Vec<(usize, u8)> = Vec::new();
    for (n, &(axis, r)) in forms.iter().enumerate() {
        for d in 0..16 {
            let least = perms
                .iter()
                .filter(|&&g| rename(g, usize::from(axis), r) == (axis, r))
                .map(|&g| apply(g, d))
                .min()
                .unwrap();
            let i = classes
                .iter()
                .position(|&c| c == (n, least))
                .unwrap_or_else(|| {
                    classes.push((n, least));
                    classes.len() - 1
                });
            // Any different values do; these spread the sums out.
            t.value[n << 4 | usize::from(d)] = (i * 45 % 127 + 1) as u8;
        }
    }
    assert!(classes.len() <= 127);
    t
});

/// Odd multipliers for [`Cube::class_hash`].
const MIX: [u32; 3] = [0x9e37_79b1, 0x85eb_ca77, 0xc2b2_ae3d];

/// Spreads two sums over the 64 bits of a hash.
#[inline(always)]
fn finish_hash(a: u32, b: u32) -> u64 {
    let x = (u64::from(a) << 32 | u64::from(b)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (x ^ x >> 32).wrapping_mul(0xd6e8_feb8_6659_fd93)
}

#[inline(always)]
fn sort4(mut v: [u8; 4]) -> [u8; 4] {
    let mut swap = |i: usize, j: usize| {
        if v[i] > v[j] {
            v.swap(i, j);
        }
    };
    swap(0, 1);
    swap(2, 3);
    swap(0, 2);
    swap(1, 3);
    swap(1, 2);
    v
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use rand::{Rng, SeedableRng};

    /// Saved tables hold these hashes, so they must never change.
    #[test]
    fn class_hashes_stay_the_same() {
        let mut sum = Cube::SOLVED.class_hash();
        let mut x = Cube::SOLVED;
        for i in 0..1000u32 {
            x = x.apply(Move::new(((i * i + 7) % 92) as u8).unwrap());
            sum = sum.rotate_left(1) ^ x.class_hash();
        }
        assert_eq!(sum, 0xf6c3_969a_5393_a96a);
    }

    /// Saved tables and seeded scrambles also depend on what each move is and does.
    #[test]
    fn moves_and_cell_hashes_stay_the_same() {
        let mut moves = 0xcbf2_9ce4_8422_2325u64;
        let (mut x, mut cells) = (Cube::SOLVED, 0u64);
        for m in Move::all() {
            let [inverse, order] = [m.inverse().index() as u8, m.order()];
            for b in m.cube().bytes().into_iter().chain([inverse, order]) {
                moves = (moves ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
            x = x.apply(m);
            cells = (0..4).fold(cells, |k, axis| k.rotate_left(1) ^ x.cell_hash(axis));
        }
        assert_eq!((moves, cells), (7060973199057927277, 13855629307628514915));
    }

    /// The formula for neighbors tells apart exactly what the exact codes do.
    #[test]
    fn hash_values_match_pair_codes() {
        use std::collections::HashMap;
        let (t, h) = (&*KEY_TABLES, &*HASH_TABLES);
        let (mut value_of, mut code_of) = (HashMap::new(), HashMap::new());
        for (a, pa) in [(0u8, 0u8), (0, 1), (1, 0), (1, 1)] {
            for axis in 0..4 {
                for pb in (0..16).filter(|&p| p != pa) {
                    for (oa, ob) in (0..12).flat_map(|oa| (0..12).map(move |ob| (oa, ob))) {
                        let code = t.neighbor[neighbor_index(a, pa, oa, axis, pb, ob)];
                        let b = a ^ 1 << axis;
                        let v = h.pair(axis, h.frame(a, pa, oa), h.frame(b, pb, ob), pa ^ pb);
                        assert_eq!(*value_of.entry(code).or_insert(v), v);
                        assert_eq!(*code_of.entry(v).or_insert(code), code);
                    }
                }
            }
        }
        assert_eq!(value_of.len(), 39);
    }

    #[test]
    fn cell_hash_ignores_one_cell_and_symmetry() {
        use crate::Move;
        let mut rng = rand::rngs::StdRng::seed_from_u64(13);
        let mut seen = std::collections::HashSet::new();
        for m in Move::all() {
            let moved = (0..16).filter(|&p| m.cube().bytes()[p] != Cube::SOLVED.bytes()[p]);
            let sides: std::collections::HashSet<usize> =
                moved.map(|p| p >> m.axis() & 1).collect();
            assert_eq!(sides.len(), 1, "{m:?}");
        }
        for _ in 0..40 {
            let c = Cube::random(&mut rng);
            let all: [u64; 4] = std::array::from_fn(|axis| c.cell_hash(axis));
            assert_eq!(c.cell_hashes([0, 1, 2, 3]), all);
            for m in Move::all() {
                let y = c.apply(m);
                assert_eq!(y.cell_hash(m.axis()), all[m.axis()]);
                for axis in (0..4).filter(|&a| a != m.axis()) {
                    assert_ne!(y.cell_hash(axis), all[axis]);
                }
            }
            for s in Symmetry::all() {
                // Where each cell goes depends on how the image is turned back.
                let x = c.conjugate(s).0;
                let mut image: [u64; 4] = std::array::from_fn(|axis| x.cell_hash(axis));
                for (axis, h) in image.iter().enumerate() {
                    assert_eq!(*h, x.hash_scalar(Some(axis)));
                }
                let mut want = all;
                image.sort_unstable();
                want.sort_unstable();
                assert_eq!(image, want);
            }
            for h in all {
                assert!(seen.insert(h));
            }
        }
    }

    #[test]
    fn class_hash_is_a_class_invariant() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(11);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let c = Cube::random(&mut rng);
            let h = c.class_hash();
            for x in c.symmetric_images() {
                assert_eq!(x.class_hash(), h);
                assert_eq!(x.class_hash_scalar(), h);
            }
            assert!(seen.insert(h));
        }
    }

    /// The tables agree with the exact pair codes for pieces anywhere: the codes
    /// depend only on the parities of `a` and `pa`, on `pa ^ pb` and on the
    /// orientations.
    #[test]
    fn pair_codes_depend_on_differences_only() {
        let t = &*KEY_TABLES;
        let mut rng = rand::rngs::StdRng::seed_from_u64(5);
        for _ in 0..20_000 {
            let a = rng.random_range(0..16u8);
            let pa = rng.random_range(0..16u8);
            let pb = (pa + rng.random_range(1..16u8)) & 15;
            let (oa, ob) = (rng.random_range(0..12u8), rng.random_range(0..12u8));
            assert_eq!(
                pair_code(a, a ^ 15)((pa, oa), (pb, ob)),
                t.opposite[opposite_index(a, pa, oa, pb, ob)],
                "{a} {pa} {oa} {pb} {ob}"
            );
            let axis = rng.random_range(0..4);
            assert_eq!(
                pair_code(a, a ^ 1 << axis)((pa, oa), (pb, ob)),
                t.neighbor[neighbor_index(a, pa, oa, axis, pb, ob)],
                "{a} {pa} {oa} {axis} {pb} {ob}"
            );
        }
    }
}
