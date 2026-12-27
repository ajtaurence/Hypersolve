//! The subgroup chain `G ⊃ H1 ⊃ KI ⊃ H3`, its move sets, and coordinates on it.
//!
//! - `H1`: every K4 part zero (each piece's I/O sticker on the W axis). 44 moves.
//! - `KI`: in H1, with the I/O-cell pieces separated (homes 0..7 on positions 0..7) and
//!   the seven O pieces untwisted. The eight I pieces' C3 twists are free. 28 moves.
//! - `H3`: every orientation zero and the cells separated. 12 moves.
//!
//! Coordinates here marked "on KI" are only meaningful for states of KI and are well
//! defined under the KI moves.

use hypersolve_core::{A4, Cube, Move};

use crate::coord::{Coordinate, IoSeparation, K4Orientation, gather2, halves};

/// `TWIST5[mask5 << 10 | digits10]`: the base-3 number formed by the 2-bit digits of
/// the positions set in a 5-bit mask, in position order.
static TWIST5: [u8; 1 << 15] = {
    let mut t = [0u8; 1 << 15];
    let mut i = 0;
    while i < 1 << 15 {
        let (mask, digits) = (i >> 10, i & 0x3ff);
        let (mut v, mut scale, mut p) = (0u32, 1u32, 0);
        while p < 5 {
            if mask >> p & 1 == 1 {
                v += ((digits >> (2 * p)) & 3) as u32 * scale;
                scale *= 3;
            }
            p += 1;
        }
        t[i] = v as u8;
        i += 1;
    }
    t
};

const POW3: [u64; 6] = [1, 3, 9, 27, 81, 243];

/// `BASE3_4[d]`: four packed 2-bit digits as a base-3 number.
static BASE3_4: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut d = 0;
    while d < 256 {
        t[d] = ((d & 3) + 3 * (d >> 2 & 3) + 9 * (d >> 4 & 3) + 27 * (d >> 6 & 3)) as u8;
        d += 1;
    }
    t
};

impl HiKiQuotient {
    /// Ranks of `states` into `out`, four at a time with AVX-512 when `k` is that
    /// tier (otherwise one at a time with [`HiKiQuotient::rank_with`]).
    #[inline]
    pub fn rank_batch<K: hypersolve_core::kernels::Kernel>(
        &self,
        k: K,
        states: &[Cube],
        out: &mut [u64],
    ) {
        #[cfg(target_arch = "x86_64")]
        if let Some(a) = k.avx512() {
            simd::rank_batch(a, states, out);
            return;
        }
        for (o, c) in out.iter_mut().zip(states) {
            *o = self.rank_with(k, c);
        }
    }

    /// [`Coordinate::rank`], using the kernel's `pext` when it is a fast instruction.
    #[inline]
    pub fn rank_with<K: hypersolve_core::kernels::Kernel>(&self, k: K, c: &Cube) -> u64 {
        if !K::HAS_PEXT {
            return self.rank(c);
        }
        const BIT3: u64 = 0x0808_0808_0808_0808;
        let (lo, hi) = halves(c);
        let hi = hi & 0x00ff_ffff_ffff_ffff; // position 15 is outside the coordinate
        let mask = (k.pext(lo, BIT3) | k.pext(hi, BIT3) << 8) as usize;
        // Bits 6–7 of the bytes holding O pieces, packed in position order.
        let (o_lo, o_hi) = (
            (lo >> 3) & 0x0101_0101_0101_0101,
            (hi >> 3) & 0x0101_0101_0101_0101,
        );
        let n_lo = o_lo.count_ones();
        let digits = k.pext(lo, o_lo * 0xc0) | k.pext(hi, o_hi * 0xc0) << (2 * n_lo);
        let twist = u64::from(BASE3_4[(digits & 0xff) as usize])
            + 81 * u64::from(BASE3_4[(digits >> 8 & 0x3f) as usize]);
        IoSeparation::rank_mask(mask) * 2187 + twist
    }
}

/// Number of moves preserving H1.
pub const N_H1_MOVES: usize = 44;

/// Moves that keep every state of `H1` in `H1` (44).
pub fn h1_moves() -> Vec<Move> {
    Move::all()
        .filter(|m| K4Orientation.rank(m.cube()) == 0)
        .collect()
}

/// Moves that keep `KI` (28).
pub fn ki_moves() -> Vec<Move> {
    Move::all().filter(|m| in_ki(m.cube())).collect()
}

/// Moves that keep `H3` (12).
pub fn h3_moves() -> Vec<Move> {
    Move::all().filter(|m| in_h3(m.cube())).collect()
}

pub fn in_h1(c: &Cube) -> bool {
    K4Orientation.rank(c) == 0
}

pub fn in_ki(c: &Cube) -> bool {
    in_h1(c) && HiKiQuotient.rank(c) == HiKiQuotient.rank(&Cube::SOLVED)
}

pub fn in_h3(c: &Cube) -> bool {
    in_ki(c) && (0..8).all(|p| c.orientation_at(p).c3() == 0)
}

/// Lehmer rank of a permutation of `0..n`; its digit sum has the permutation's parity.
#[inline(always)]
fn lehmer(a: &[u8]) -> (u64, bool) {
    // Digit k counts later, smaller elements: a[k] minus the earlier, smaller ones.
    let n = a.len();
    let (mut r, mut parity, mut seen) = (0u64, false, 0u32);
    for (k, &x) in a.iter().enumerate() {
        // Wrapping, because table fingerprints also rank states outside the subgroup,
        // whose values aren't permutations (and mean nothing, but must not change).
        let bit = 1u32.wrapping_shl(u32::from(x));
        let d = u64::from(x).wrapping_sub(u64::from((seen & (bit - 1)).count_ones()));
        seen |= bit;
        r = r.wrapping_mul((n - k) as u64).wrapping_add(d);
        parity ^= d & 1 == 1;
    }
    (r, parity)
}

fn unlehmer(mut r: u64, n: usize) -> (Vec<u8>, bool) {
    let mut digits = vec![0u64; n];
    for k in (0..n).rev() {
        let base = (n - k) as u64;
        digits[k] = r % base;
        r /= base;
    }
    let mut left: Vec<u8> = (0..n as u8).collect();
    let mut parity = false;
    let out = digits
        .iter()
        .map(|&d| {
            parity ^= d & 1 == 1;
            left.remove(d as usize)
        })
        .collect();
    (out, parity)
}

const fn factorial(n: u64) -> u64 {
    if n == 0 { 1 } else { n * factorial(n - 1) }
}

/// `H1 / KI` cosets: which positions hold O pieces, and the C3 twists of the pieces
/// at those positions, in position order: `6435 × 3^7 = 14 073 345`. Defined on all
/// states and well defined under all moves (only H1 moves are used for it).
#[derive(Copy, Clone, Debug, Default)]
pub struct HiKiQuotient;

impl Coordinate for HiKiQuotient {
    fn name(&self) -> &str {
        "h1-ki"
    }

    fn size(&self) -> u64 {
        IoSeparation.size() * 2187
    }

    #[inline]
    fn rank(&self, c: &Cube) -> u64 {
        // The C3 digits (bits 6–7) of all positions, and which positions hold O
        // pieces; then the O digits in position order, five positions at a time.
        let (lo, hi) = halves(c);
        let digits = (gather2(lo, 6) | gather2(hi, 6) << 16) as usize;
        let mask = IoSeparation::mask(c);
        let chunk = |j: usize| {
            let m = mask >> (5 * j) & 31;
            (
                u64::from(TWIST5[m << 10 | (digits >> (10 * j) & 0x3ff)]),
                m.count_ones() as usize,
            )
        };
        let (t0, n0) = chunk(0);
        let (t1, n1) = chunk(1);
        let (t2, _) = chunk(2);
        let twist = t0 + POW3[n0] * (t1 + POW3[n1] * t2);
        IoSeparation::rank_mask(mask) * 2187 + twist
    }

    fn unrank(&self, i: u64) -> Cube {
        let occ = IoSeparation.unrank(i / 2187);
        let mut t = i % 2187;
        let mut pieces = [0u8; 16];
        let mut ori = [A4::IDENTITY; 16];
        let mut sum = 0;
        for p in 0..16 {
            pieces[p] = occ.piece_at(p as u8);
            if p < 15 && pieces[p] >= 8 {
                let c = (t % 3) as u8;
                t /= 3;
                sum += c;
                ori[p] = A4::from_parts(0, c);
            }
        }
        // Balance the C3 total on an I piece.
        let p = (0..15).find(|&p| pieces[p] < 8).unwrap();
        ori[p] = A4::from_parts(0, (3 - sum % 3) % 3);
        Cube::from_parts(pieces, ori).expect("valid coset representative")
    }
}

#[cfg(target_arch = "x86_64")]
mod simd {
    use std::arch::x86_64::*;

    use hypersolve_core::Cube;
    use hypersolve_core::kernels::Avx512;

    use super::HiKiQuotient;
    use crate::coord::IoSeparation;

    #[inline]
    pub(super) fn rank_batch(k: Avx512, states: &[Cube], out: &mut [u64]) {
        let n = states.len().min(out.len());
        let (chunks, rest) = states[..n].as_chunks::<4>();
        let (outs, out_rest) = out[..n].as_chunks_mut::<4>();
        for (c, o) in chunks.iter().zip(outs) {
            // SAFETY: an `Avx512` token exists only if the features `rank4` enables
            // (AVX-512 F/BW/VL) were detected.
            *o = unsafe { rank4(c) };
        }
        for (c, o) in rest.iter().zip(out_rest) {
            *o = HiKiQuotient.rank_with(k, c);
        }
    }

    /// The H1/KI ranks of four states (one per 128-bit lane).
    ///
    /// The O pieces' C3 digits are weighted by `3^(number of O positions before)`:
    /// a per-lane prefix count of the O bytes indexes a `pshufb` table of weights,
    /// digit × weight is formed with masks (digits are 0..2), and `sad` sums the
    /// bytes. Weights for the first four O positions (≤ 27) and the last three
    /// (scaled by 81) are summed separately so every byte stays small.
    #[inline]
    #[target_feature(enable = "avx512f,avx512bw,avx512vl")]
    fn rank4(states: &[Cube; 4]) -> [u64; 4] {
        // SAFETY: four contiguous 16-byte states are 64 readable bytes.
        let z = unsafe { _mm512_loadu_si512(states.as_ptr().cast()) };
        // Position 15 (the fixed piece) is outside the coordinate.
        let o: u64 = _mm512_test_epi8_mask(z, _mm512_set1_epi8(0x08)) & 0x7fff_7fff_7fff_7fff;
        let ones = _mm512_maskz_set1_epi8(o, 1);
        let mut s = _mm512_add_epi8(ones, _mm512_bslli_epi128::<1>(ones));
        s = _mm512_add_epi8(s, _mm512_bslli_epi128::<2>(s));
        s = _mm512_add_epi8(s, _mm512_bslli_epi128::<4>(s));
        s = _mm512_add_epi8(s, _mm512_bslli_epi128::<8>(s));
        let before = _mm512_sub_epi8(s, ones);
        let lane = |w: [i8; 16]| {
            _mm512_broadcast_i32x4(_mm_setr_epi8(
                w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7], w[8], w[9], w[10], w[11], w[12],
                w[13], w[14], w[15],
            ))
        };
        let wl = _mm512_maskz_shuffle_epi8(
            o,
            lane([1, 3, 9, 27, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            before,
        );
        let wh = _mm512_maskz_shuffle_epi8(
            o,
            lane([0, 0, 0, 0, 1, 3, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            before,
        );
        let d = _mm512_and_si512(_mm512_srli_epi16::<6>(z), _mm512_set1_epi8(3));
        let d1 = _mm512_test_epi8_mask(d, _mm512_set1_epi8(1));
        let d2 = _mm512_test_epi8_mask(d, _mm512_set1_epi8(2));
        let times = |w: __m512i| {
            _mm512_add_epi8(
                _mm512_maskz_mov_epi8(d1, w),
                _mm512_maskz_mov_epi8(d2, _mm512_add_epi8(w, w)),
            )
        };
        let zero = _mm512_setzero_si512();
        let sl = _mm512_sad_epu8(times(wl), zero);
        let sh = _mm512_sad_epu8(times(wh), zero);
        // 81·sh = 64·sh + 16·sh + sh (no 64-bit multiply in AVX-512F).
        let sh81 = _mm512_add_epi64(
            _mm512_add_epi64(_mm512_slli_epi64::<6>(sh), _mm512_slli_epi64::<4>(sh)),
            sh,
        );
        let t = _mm512_add_epi64(sl, sh81);
        let mut lanes = [0u64; 8];
        // SAFETY: `lanes` is 64 writable bytes.
        unsafe { _mm512_storeu_si512(lanes.as_mut_ptr().cast(), t) };
        std::array::from_fn(|i| {
            let mask = (o >> (16 * i)) as usize & 0x7fff;
            IoSeparation::rank_mask(mask) * 2187 + lanes[2 * i] + lanes[2 * i + 1]
        })
    }
}

/// Permutation within KI: the I pieces on positions 0..7 and O pieces on 8..14,
/// with even total parity: `8! · 7! / 2 = 101 606 400`. On KI (orientations ignored),
/// and so also the whole state of H3.
#[derive(Copy, Clone, Debug, Default)]
pub struct KiPermutation;

impl Coordinate for KiPermutation {
    fn name(&self) -> &str {
        "ki-perm"
    }

    fn size(&self) -> u64 {
        factorial(8) * factorial(7) / 2
    }

    // Always inlined so that it takes the caller's target features (popcnt).
    #[inline(always)]
    fn rank(&self, c: &Cube) -> u64 {
        let b = c.bytes();
        let i: [u8; 8] = std::array::from_fn(|p| b[p] & 15);
        let o: [u8; 7] = std::array::from_fn(|p| (b[p + 8] & 15).wrapping_sub(8));
        let (ri, _) = lehmer(&i);
        let (ro, _) = lehmer(&o);
        ri * (factorial(7) / 2) + ro / 2
    }

    fn unrank(&self, idx: u64) -> Cube {
        let half = factorial(7) / 2;
        let (i, pi) = unlehmer(idx / half, 8);
        let j = idx % half;
        let (mut o, mut po) = unlehmer(2 * j, 7);
        if po != pi {
            (o, po) = unlehmer(2 * j + 1, 7);
        }
        debug_assert_eq!(po, pi);
        let mut pieces = [15u8; 16];
        pieces[..8].copy_from_slice(&i);
        for (p, &x) in o.iter().enumerate() {
            pieces[p + 8] = x + 8;
        }
        Cube::from_parts(pieces, [A4::IDENTITY; 16]).expect("even permutation")
    }
}

/// The I pieces of KI: their permutation and C3 twists, `8! · 3^7 = 88 179 840`.
#[derive(Copy, Clone, Debug, Default)]
pub struct KiIPieces;

impl Coordinate for KiIPieces {
    fn name(&self) -> &str {
        "ki-i"
    }

    fn size(&self) -> u64 {
        factorial(8) * 2187
    }

    // Always inlined so that it takes the caller's target features (popcnt).
    #[inline(always)]
    fn rank(&self, c: &Cube) -> u64 {
        let b = c.bytes();
        let i: [u8; 8] = std::array::from_fn(|p| b[p] & 15);
        let (ri, _) = lehmer(&i);
        let mut t = 0u64;
        for p in (0..7).rev() {
            t = t * 3 + u64::from(b[p] >> 6);
        }
        ri * 2187 + t
    }

    fn unrank(&self, idx: u64) -> Cube {
        let (i, parity) = unlehmer(idx / 2187, 8);
        let mut t = idx % 2187;
        let mut pieces: [u8; 16] = std::array::from_fn(|p| p as u8);
        pieces[..8].copy_from_slice(&i);
        if parity {
            pieces.swap(8, 9);
        }
        let mut ori = [A4::IDENTITY; 16];
        let mut sum = 0;
        for o in ori.iter_mut().take(7) {
            let c = (t % 3) as u8;
            t /= 3;
            sum += c;
            *o = A4::from_parts(0, c);
        }
        ori[7] = A4::from_parts(0, (3 - sum % 3) % 3);
        Cube::from_parts(pieces, ori).expect("valid KI state")
    }
}

/// The O pieces' permutation and the I pieces' twists, `7! · 3^7 = 11 022 480`.
#[derive(Copy, Clone, Debug, Default)]
pub struct KiOPermITwist;

impl Coordinate for KiOPermITwist {
    fn name(&self) -> &str {
        "ki-o-it"
    }

    fn size(&self) -> u64 {
        factorial(7) * 2187
    }

    // Always inlined so that it takes the caller's target features (popcnt).
    #[inline(always)]
    fn rank(&self, c: &Cube) -> u64 {
        let b = c.bytes();
        let o: [u8; 7] = std::array::from_fn(|p| (b[p + 8] & 15).wrapping_sub(8));
        let (ro, _) = lehmer(&o);
        let mut t = 0u64;
        for p in (0..7).rev() {
            t = t * 3 + u64::from(b[p] >> 6);
        }
        ro * 2187 + t
    }

    fn unrank(&self, idx: u64) -> Cube {
        let (o, parity) = unlehmer(idx / 2187, 7);
        let mut t = idx % 2187;
        let mut pieces: [u8; 16] = std::array::from_fn(|p| p as u8);
        for (p, &x) in o.iter().enumerate() {
            pieces[p + 8] = x + 8;
        }
        if parity {
            pieces.swap(0, 1);
        }
        let mut ori = [A4::IDENTITY; 16];
        let mut sum = 0;
        for o in ori.iter_mut().take(7) {
            let c = (t % 3) as u8;
            t /= 3;
            sum += c;
            *o = A4::from_parts(0, c);
        }
        ori[7] = A4::from_parts(0, (3 - sum % 3) % 3);
        // Twists are stored by position; the swap above moved pieces, not twists.
        Cube::from_parts(pieces, ori).expect("valid KI state")
    }
}

impl KiOPermITwist {
    /// The bits the coordinate depends on, packed into 35 bits: the I twists (bits
    /// 6–7 of positions 0–6) and the O pieces' homes (low 3 bits of positions 8–14).
    /// One-to-one with [`Coordinate::rank`] on KI, and much cheaper, for hashed
    /// lookups ([`crate::near::NearTable`]).
    #[inline(always)]
    pub fn key_with<K: hypersolve_core::kernels::Kernel>(&self, k: K, c: &Cube) -> u64 {
        let (lo, hi) = halves(c);
        k.pext(lo, 0x00c0_c0c0_c0c0_c0c0) | k.pext(hi, 0x0007_0707_0707_0707) << 14
    }
}

/// A pattern database coordinate on H1: the ordered positions of a subset of pieces
/// and their C3 twists, `P(15, k) · 3^k` values. Its distance under the H1 moves is a
/// lower bound on solving an H1 state with H1 moves. Defined on H1 (K4 parts zero).
#[derive(Clone, Debug)]
pub struct H1Pieces {
    pieces: Box<[u8]>,
    name: String,
    /// `P(15, k)`.
    arrangements: u64,
    pow3: u64,
}

impl H1Pieces {
    /// A coordinate over `pieces` (distinct homes in `0..15`; at most 13, so two
    /// pieces remain to fix permutation parity).
    pub fn new(pieces: &[u8]) -> H1Pieces {
        assert!(pieces.len() <= 13 && pieces.iter().all(|&p| p < 15));
        let mut sorted = pieces.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), pieces.len(), "pieces must be distinct");
        let k = pieces.len() as u64;
        let name = format!(
            "h1-pieces-{}",
            pieces.iter().map(|p| format!("{p:x}")).collect::<String>()
        );
        H1Pieces {
            pieces: pieces.into(),
            name,
            arrangements: (15 - k + 1..=15).product(),
            pow3: 3u64.pow(k as u32),
        }
    }

    pub fn pieces(&self) -> &[u8] {
        &self.pieces
    }
}

impl Coordinate for H1Pieces {
    fn name(&self) -> &str {
        &self.name
    }

    fn size(&self) -> u64 {
        self.arrangements * self.pow3
    }

    #[inline]
    fn rank(&self, c: &Cube) -> u64 {
        let b = c.bytes();
        let mut at = [0u8; 16];
        for (p, &x) in b.iter().enumerate() {
            at[(x & 15) as usize] = p as u8;
        }
        let (mut r, mut t, mut scale, mut used) = (0u64, 0u64, 1u64, 0u32);
        for (j, &piece) in self.pieces.iter().enumerate() {
            let p = at[piece as usize];
            let d = u64::from(p) - u64::from((used & ((1 << p) - 1)).count_ones());
            used |= 1 << p;
            r = r * (15 - j as u64) + d;
            t += u64::from(b[p as usize] >> 6) * scale;
            scale *= 3;
        }
        r * self.pow3 + t
    }

    fn unrank(&self, i: u64) -> Cube {
        let k = self.pieces.len();
        let (mut r, mut t) = (i / self.pow3, i % self.pow3);
        let mut digits = vec![0u64; k];
        for j in (0..k).rev() {
            let base = 15 - j as u64;
            digits[j] = r % base;
            r /= base;
        }
        let mut free: Vec<u8> = (0..15).collect();
        let mut pieces = [15u8; 16];
        let mut ori = [A4::IDENTITY; 16];
        let mut sum = 0;
        for (j, &d) in digits.iter().enumerate() {
            let p = free.remove(d as usize);
            pieces[p as usize] = self.pieces[j];
            let c = (t % 3) as u8;
            t /= 3;
            sum += c;
            ori[p as usize] = A4::from_parts(0, c);
        }
        let others: Vec<u8> = (0..15).filter(|x| !self.pieces.contains(x)).collect();
        for (&p, &x) in free.iter().zip(&others) {
            pieces[p as usize] = x;
        }
        // Balance the C3 total on a piece outside the subset.
        ori[free[0] as usize] = A4::from_parts(0, (3 - sum % 3) % 3);
        Cube::from_parts(pieces, ori).unwrap_or_else(|_| {
            // Odd permutation: swap two pieces outside the subset (twists stay by
            // position, so the C3 total is unchanged).
            pieces.swap(free[0] as usize, free[1] as usize);
            Cube::from_parts(pieces, ori).expect("valid H1 representative")
        })
    }
}

/// Random states of a subgroup: random words in its moves (deterministic).
pub fn random_words(moves: &[Move], len: usize, count: usize, seed: u64) -> Vec<Cube> {
    let mut s = seed;
    let mut next = move || {
        s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    (0..count)
        .map(|_| {
            (0..len).fold(Cube::SOLVED, |c, _| {
                c.apply(moves[(next() % moves.len() as u64) as usize])
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coord::{check_well_defined_on, is_symmetric};

    #[test]
    fn move_set_sizes() {
        for (moves, n) in [(h1_moves(), 44), (ki_moves(), 28), (h3_moves(), 12)] {
            assert_eq!(moves.len(), n);
            assert!(is_symmetric(&moves));
        }
    }

    #[test]
    fn lehmer_round_trips() {
        for n in [5, 7, 8] {
            for r in (0..factorial(n as u64)).step_by(7) {
                let (p, par) = unlehmer(r, n);
                assert_eq!(lehmer(&p), (r, par));
                // Parity is that of the permutation.
                let inversions = (0..n)
                    .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
                    .filter(|&(i, j)| p[i] > p[j])
                    .count();
                assert_eq!(par, inversions % 2 == 1);
            }
        }
    }

    #[test]
    fn coordinates_are_well_defined() {
        let h1 = h1_moves();
        let ki = ki_moves();
        let h1_states = random_words(&h1, 60, 200, 1);
        let ki_states = random_words(&ki, 60, 200, 2);
        assert!(ki_states.iter().all(in_ki));
        check_well_defined_on(&HiKiQuotient, &h1, &h1_states);
        for coord in [
            &KiPermutation as &dyn Coordinate,
            &KiIPieces,
            &KiOPermITwist,
        ] {
            check_well_defined_on(coord, &ki, &ki_states);
        }
    }

    #[test]
    fn fast_quotient_rank_matches_reference() {
        for c in random_words(&h1_moves(), 50, 3000, 9)
            .iter()
            .chain(&random_words(
                &Move::all().collect::<Vec<_>>(),
                50,
                3000,
                10,
            ))
        {
            let b = c.bytes();
            let (mut twist, mut scale) = (0u64, 1u64);
            for &byte in &b[..15] {
                if byte & 15 >= 8 {
                    twist += u64::from(byte >> 6) * scale;
                    scale *= 3;
                }
            }
            assert_eq!(HiKiQuotient.rank(c), IoSeparation.rank(c) * 2187 + twist);
            assert_eq!(
                HiKiQuotient.rank_with(hypersolve_core::kernels::Scalar, c),
                HiKiQuotient.rank(c)
            );
            struct Check(Cube);
            impl hypersolve_core::kernels::WithKernel for Check {
                type Output = u64;
                fn run<K: hypersolve_core::kernels::Kernel>(self, k: K) -> u64 {
                    HiKiQuotient.rank_with(k, &self.0)
                }
            }
            assert_eq!(
                hypersolve_core::kernels::dispatch(Check(*c)),
                HiKiQuotient.rank(c)
            );
        }
    }

    #[test]
    fn batched_quotient_rank_matches() {
        use hypersolve_core::kernels::{Kernel, Scalar, WithKernel, dispatch};
        struct Batch(Vec<Cube>);
        impl WithKernel for Batch {
            type Output = Vec<u64>;
            fn run<K: Kernel>(self, k: K) -> Vec<u64> {
                let mut out = vec![0; self.0.len()];
                HiKiQuotient.rank_batch(k, &self.0, &mut out);
                out
            }
        }
        let states = random_words(&h1_moves(), 50, 1003, 11);
        let want: Vec<u64> = states.iter().map(|c| HiKiQuotient.rank(c)).collect();
        for len in [0, 1, 3, 4, 5, 8, 1003] {
            assert_eq!(dispatch(Batch(states[..len].to_vec())), want[..len]);
            assert_eq!(Batch(states[..len].to_vec()).run(Scalar), want[..len]);
        }
        #[cfg(target_arch = "x86_64")]
        if let Some(a) = hypersolve_core::kernels::Avx512::detect() {
            assert_eq!(Batch(states.clone()).run(a), want);
        }
    }

    #[test]
    fn h1_pieces_coordinate() {
        let h1 = h1_moves();
        let states = random_words(&h1, 60, 300, 12);
        for pieces in [&[0u8, 9, 3][..], &[8, 9, 10, 11, 12, 13], &[0, 1, 2, 3, 4]] {
            let coord = H1Pieces::new(pieces);
            check_well_defined_on(&coord, &h1, &states);
            assert_eq!(
                coord.rank(&Cube::SOLVED),
                coord.rank(&coord.unrank(coord.rank(&Cube::SOLVED)))
            );
            let n = coord.size();
            for i in (0..n).step_by((n / 2000).max(1) as usize).chain([n - 1]) {
                let c = coord.unrank(i);
                assert_eq!(coord.rank(&c), i);
                assert!(in_h1(&c));
            }
        }
    }

    #[test]
    fn capped_nibble_table_is_a_lower_bound() {
        use crate::table::{BuildOptions, Encoding, build};
        let ki = ki_moves();
        let nib = build(
            &KiOPermITwist,
            &ki,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        let mod3 = build(&KiOPermITwist, &ki, Encoding::Mod3, BuildOptions::default());
        assert_eq!(mod3.radius(), 18);
        assert!(nib.is_capped());
        assert_eq!(nib.radius(), 14);
        assert_eq!(nib.layers(), &mod3.layers()[..15]);
        assert_eq!(nib.beyond(), mod3.layers()[15..].iter().sum::<u64>());
        for i in (0..KiOPermITwist.size()).step_by(9973) {
            let exact = mod3.exact_depth(&KiOPermITwist, &ki, i).unwrap();
            let v = nib.get(i);
            assert!(
                if v == 15 { exact >= 15 } else { v == exact },
                "{i}: {v} vs {exact}"
            );
        }
    }

    #[test]
    fn o_perm_i_twist_key_is_one_to_one_with_the_rank() {
        use std::collections::HashMap;
        struct Key(Cube);
        impl hypersolve_core::kernels::WithKernel for Key {
            type Output = u64;
            fn run<K: hypersolve_core::kernels::Kernel>(self, k: K) -> u64 {
                KiOPermITwist.key_with(k, &self.0)
            }
        }
        let mut by_key: HashMap<u64, u64> = HashMap::new();
        let mut by_rank: HashMap<u64, u64> = HashMap::new();
        for c in random_words(&ki_moves(), 40, 20_000, 11) {
            let (key, rank) = (
                KiOPermITwist.key_with(hypersolve_core::kernels::Scalar, &c),
                KiOPermITwist.rank(&c),
            );
            assert_eq!(hypersolve_core::kernels::dispatch(Key(c)), key);
            assert_eq!(*by_key.entry(key).or_insert(rank), rank);
            assert_eq!(*by_rank.entry(rank).or_insert(key), key);
        }
        assert!(by_key.len() > 10_000);
    }

    #[test]
    fn unrank_round_trips() {
        for coord in [
            &HiKiQuotient as &dyn Coordinate,
            &KiPermutation,
            &KiIPieces,
            &KiOPermITwist,
        ] {
            let n = coord.size();
            for i in (0..n).step_by((n / 3000).max(1) as usize).chain([n - 1]) {
                let c = coord.unrank(i);
                assert_eq!(coord.rank(&c), i, "{}", coord.name());
                if coord.name() != "h1-ki" {
                    assert!(in_ki(&c), "{} {i}", coord.name());
                }
            }
        }
    }
}
