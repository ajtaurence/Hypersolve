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

/// The axis permutation with S4 index `i`.
fn s4_perm(i: u8) -> [u8; 4] {
    let a = A4::new(i % 12).unwrap().perm();
    if i < 12 {
        a
    } else {
        a.map(|x| [1, 0, 2, 3][x as usize])
    }
}

static S4_TABLES: LazyLock<S4> = LazyLock::new(|| {
    let perms: Vec<[u8; 4]> = (0..24).map(s4_perm).collect();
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

    /// The conjugate `S X S⁻¹`, renormalized, without its frame: the same state as
    /// `self.conjugate(s).0`, with vector instructions where available.
    #[inline]
    pub fn image(&self, s: Symmetry) -> Cube {
        #[cfg(target_arch = "x86_64")]
        if let Some(t) = x86::Tables::get() {
            // SAFETY: the tables exist only if the CPU has the features.
            return unsafe { x86::conjugate(t, self, s.0) };
        }
        self.conjugate(s).0
    }

    /// [`Cube::image`] of every state in `xs`, written to the front of `out`. Faster
    /// per state than separate calls: the vector path can't inline into callers
    /// compiled without VBMI.
    pub fn images(xs: &[Cube], s: Symmetry, out: &mut [Cube]) {
        assert!(out.len() >= xs.len());
        #[cfg(target_arch = "x86_64")]
        if let Some(t) = x86::Tables::get() {
            // SAFETY: the tables exist only if the CPU has the features.
            return unsafe { x86::images(t, xs, s.0, out) };
        }
        for (x, y) in xs.iter().zip(out) {
            *y = x.conjugate(s).0;
        }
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

#[cfg(target_arch = "x86_64")]
mod x86;

// Fast class representatives.
//
// A frame `S` with `S(h) = 15` (pivot `h`) views the puzzle from piece `h`; the 384
// frames are 16 pivots times the 24 axis permutations. Instead of computing all 768
// images, [`Cube::representative`] ranks the 32 pivots (16 for the state, 16 for its
// inverse) by invariants of how the pivot piece sits relative to its opposite piece
// and its four neighbours, then orders the neighbours to fix the axis permutation.
// Only the images under the few frames that survive are computed. Every choice is
// made from class invariants, so the minimum image is the same for every member of
// the class.

/// Tables for [`Cube::representative`].
struct KeyTables {
    /// The 24 frames with pivot `h`.
    pivot: [[u16; 24]; 16],
    /// For each frame with pivot `h`, `j` such that neighbour `h ^ (1 << i)` goes to
    /// label `15 ^ (1 << j)`, packed two bits per `i`.
    slots: [u8; N_SYMMETRIES],
    /// The frame with pivot `h` and the given packed slots.
    by_slots: [[u16; 256]; 16],
    /// Pair codes of a piece and its opposite, by [`opposite_index`] (9 KB).
    opposite: Box<[u8]>,
    /// Pair codes of a piece and a neighbour, by [`neighbour_index`] (36 KB).
    neighbour: Box<[u8]>,
}

/// The exact pair code: over the frames with pivot `a`, the smallest `(label, position,
/// orientation)` of piece `b` in the image, as `label << 8 | position << 4 |
/// orientation`. Only the two pieces matter, so the other positions hold filler.
fn pair_code_exact(a: u8, pa: u8, oa: u8, b: u8, pb: u8, ob: u8) -> u16 {
    let filler = (0..16).find(|&c| c != a && c != b).unwrap();
    let mut raw = [filler; 16];
    raw[pa as usize] = a | oa << 4;
    raw[pb as usize] = b | ob << 4;
    let x = Cube::from_bytes_unchecked(raw);
    Symmetry::all()
        .filter(|s| s.data().pos[a as usize] == 15)
        .map(|s| {
            let y = x.conjugate(s).0.bytes();
            let l = s.data().pos[b as usize];
            let q = y.iter().position(|&v| v & 15 == l).unwrap() as u16;
            u16::from(l) << 8 | q << 4 | u16::from(y[q as usize] >> 4)
        })
        .min()
        .unwrap()
}

// The pair codes depend on the pieces' homes and positions only through the parities
// of `a` and `pa` and the difference `pa ^ pb` (checked by test). The label in the
// code is constant (0 for the opposite piece, 7 for a neighbour), so a byte holds the
// rest.

#[inline(always)]
fn parities(a: u8, pa: u8) -> usize {
    ((a.count_ones() & 1) << 1 | (pa.count_ones() & 1)) as usize
}

/// Index into [`KeyTables::opposite`] for piece `a` and its opposite `a ^ 15`.
#[inline(always)]
fn opposite_index(a: u8, pa: u8, oa: u8, pb: u8, ob: u8) -> usize {
    (parities(a, pa) << 4 | usize::from(pa ^ pb)) * 144 + usize::from(oa) * 12 + usize::from(ob)
}

/// Index into [`KeyTables::neighbour`] for piece `a` and its neighbour `a ^ 1 << axis`.
#[inline(always)]
fn neighbour_index(a: u8, pa: u8, oa: u8, axis: usize, pb: u8, ob: u8) -> usize {
    (parities(a, pa) << 6 | axis << 4 | usize::from(pa ^ pb)) * 144
        + usize::from(oa) * 12
        + usize::from(ob)
}

static KEY_TABLES: LazyLock<KeyTables> = LazyLock::new(|| {
    let mut pivot = [[0u16; 24]; 16];
    let mut count = [0usize; 16];
    let mut slots = [0u8; N_SYMMETRIES];
    let mut by_slots = [[u16::MAX; 256]; 16];
    for s in Symmetry::all() {
        let pos = &s.data().pos;
        let h = pos.iter().position(|&q| q == 15).unwrap();
        pivot[h][count[h]] = s.0;
        count[h] += 1;
        let mut packed = 0u8;
        for i in 0..4 {
            let j = (pos[h ^ 1 << i] ^ 15).trailing_zeros() as u8;
            debug_assert_eq!(pos[h ^ 1 << i] ^ 15, 1 << j);
            packed |= j << (2 * i);
        }
        slots[s.index()] = packed;
        by_slots[h][packed as usize] = s.0;
    }
    // Three bytes of padding, for 32-bit gathers.
    let mut opposite = vec![0; 4 * 16 * 144 + 3];
    let mut neighbour = vec![0; 4 * 4 * 16 * 144 + 3];
    let byte = |code: u16, label: u16| {
        assert_eq!(code >> 8, label, "pair code label");
        code as u8
    };
    for a in [15, 14] {
        for pa in [15, 14] {
            for m in 1..16u8 {
                let pb = pa ^ m;
                for oa in 0..12u8 {
                    for ob in 0..12u8 {
                        opposite[opposite_index(a, pa, oa, pb, ob)] =
                            byte(pair_code_exact(a, pa, oa, a ^ 15, pb, ob), 0);
                        for axis in 0..4 {
                            neighbour[neighbour_index(a, pa, oa, axis, pb, ob)] =
                                byte(pair_code_exact(a, pa, oa, a ^ 1 << axis, pb, ob), 7);
                        }
                    }
                }
            }
        }
    }
    KeyTables {
        pivot,
        slots,
        by_slots,
        opposite: opposite.into_boxed_slice(),
        neighbour: neighbour.into_boxed_slice(),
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

    /// The codes of pivot `i` (`16 z + a`) and its four neighbours.
    fn neighbour_codes(&self, i: usize) -> [u8; 4] {
        let t = &*KEY_TABLES;
        let (p, o) = (&self.place[i >> 4], &self.ori[i >> 4]);
        let a = i & 15;
        std::array::from_fn(|axis| {
            let b = a ^ 1 << axis;
            t.neighbour[neighbour_index(a as u8, p[a], o[a], axis, p[b], o[b])]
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
            |_, i| poses.neighbour_codes(i),
            |z, f| z.conjugate(Symmetry(f)).0.to_u128(),
        )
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
    /// (bit `16 z + a`). `codes(k, i)` gives the neighbour codes of the `k`-th of
    /// those pivots, `i`; `image(z, f)` gives the image of `z` under frame `f`.
    #[inline(always)]
    fn finish_representative(
        &self,
        mut pivots: u32,
        mut neighbour_codes: impl FnMut(usize, usize) -> [u8; 4],
        mut image: impl FnMut(&Cube, u16) -> u128,
    ) -> Cube {
        let t = &*KEY_TABLES;
        // Of the pivots, the ones whose sorted neighbour codes are smallest.
        let mut best = [u8::MAX; 4];
        let mut chosen = [(0u8, [0u8; 4]); 32];
        let mut n = 0;
        let mut k = 0;
        while pivots != 0 {
            let i = pivots.trailing_zeros() as usize;
            pivots &= pivots - 1;
            let codes = neighbour_codes(k, i);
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

        // Frames sending the neighbours to labels in sorted order; the smallest image.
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
                pair_code_exact(a, pa, oa, a ^ 15, pb, ob),
                u16::from(t.opposite[opposite_index(a, pa, oa, pb, ob)]),
                "{a} {pa} {oa} {pb} {ob}"
            );
            let axis = rng.random_range(0..4);
            assert_eq!(
                pair_code_exact(a, pa, oa, a ^ 1 << axis, pb, ob),
                0x700 | u16::from(t.neighbour[neighbour_index(a, pa, oa, axis, pb, ob)]),
                "{a} {pa} {oa} {axis} {pb} {ob}"
            );
        }
    }
}
