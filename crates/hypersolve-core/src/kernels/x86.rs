//! x86 kernels: SSSE3 (one state per register) and AVX-512 (four per register).
//!
//! A state is one 128-bit lane: byte `p` holds the piece in bits 0–3, the K4 part of
//! its orientation in bits 4–5 and the C3 part in bits 6–7. Composing `a` then `b`:
//!
//! 1. gather `g[q] = a[b[q] & 15]` with `pshufb`;
//! 2. orientation `b_o ∘ g_o` via the semidirect product A4 = K4 ⋊ C3: K4 part
//!    `b_k ⊕ K4_ROT[4·b_c + g_k]`, C3 part `C3_ADD[4·b_c + g_c]`, each one more
//!    16-entry `pshufb`.
//!
//! The 128-bit kernel needs only SSSE3 (`pshufb`), so it serves both tiers. The
//! 512-bit version does four independent states (or four moves) at once, since
//! `vpshufb` shuffles within each 128-bit lane.

use std::arch::x86_64::*;

use super::{Kernel, WithKernel};
use crate::a4::{C3_ADD, K4_ROT};
use crate::cube::Cube;
use crate::moves::{Move, N_MOVES};

/// Token proving the CPU supports SSSE3.
#[derive(Copy, Clone, Debug)]
pub struct Ssse3 {
    _private: (),
}

impl Ssse3 {
    pub fn detect() -> Option<Ssse3> {
        is_x86_feature_detected!("ssse3").then_some(Ssse3 { _private: () })
    }
}

/// Token proving the CPU supports AVX-512 F, BW and VL.
#[derive(Copy, Clone, Debug)]
pub struct Avx512 {
    _private: (),
}

impl Avx512 {
    pub fn detect() -> Option<Avx512> {
        // BMI and POPCNT are present on every AVX-512 CPU; checking them lets this
        // tier use `pext` and hardware bit counts.
        let ok = is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vl")
            && is_x86_feature_detected!("bmi1")
            && is_x86_feature_detected!("bmi2")
            && is_x86_feature_detected!("popcnt");
        ok.then_some(Avx512 { _private: () })
    }
}

/// `K4_ROT` shifted into bits 4–5.
const ROT_HI: [u8; 16] = {
    let mut t = [0; 16];
    let mut i = 0;
    while i < 16 {
        t[i] = K4_ROT[i] << 4;
        i += 1;
    }
    t
};

/// `C3_ADD` shifted into bits 6–7.
const CADD_HI: [u8; 16] = {
    let mut t = [0; 16];
    let mut i = 0;
    while i < 16 {
        t[i] = C3_ADD[i] << 6;
        i += 1;
    }
    t
};

#[inline]
#[target_feature(enable = "ssse3")]
pub(crate) fn then_x(a: __m128i, b: __m128i) -> __m128i {
    let lo = _mm_set1_epi8(0x0f);
    let m03 = _mm_set1_epi8(0x03);
    // SAFETY: the tables are 16 bytes.
    let (rot, cadd) = unsafe {
        (
            _mm_loadu_si128(ROT_HI.as_ptr().cast()),
            _mm_loadu_si128(CADD_HI.as_ptr().cast()),
        )
    };
    let g = _mm_shuffle_epi8(a, _mm_and_si128(b, lo));
    let gk = _mm_and_si128(_mm_srli_epi16::<4>(g), m03);
    let gc = _mm_and_si128(_mm_srli_epi16::<6>(g), m03);
    let bc4 = _mm_and_si128(_mm_srli_epi16::<4>(b), _mm_set1_epi8(0x0c));
    let k = _mm_xor_si128(
        _mm_and_si128(b, _mm_set1_epi8(0x30)),
        _mm_shuffle_epi8(rot, _mm_or_si128(bc4, gk)),
    );
    let c = _mm_shuffle_epi8(cadd, _mm_or_si128(bc4, gc));
    _mm_or_si128(_mm_or_si128(_mm_and_si128(g, lo), k), c)
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw")]
fn then_z(a: __m512i, b: __m512i) -> __m512i {
    let lo = _mm512_set1_epi8(0x0f);
    let m03 = _mm512_set1_epi8(0x03);
    // SAFETY: the tables are 16 bytes.
    let (rot, cadd) = unsafe {
        (
            _mm512_broadcast_i32x4(_mm_loadu_si128(ROT_HI.as_ptr().cast())),
            _mm512_broadcast_i32x4(_mm_loadu_si128(CADD_HI.as_ptr().cast())),
        )
    };
    let g = _mm512_shuffle_epi8(a, _mm512_and_si512(b, lo));
    let gk = _mm512_and_si512(_mm512_srli_epi16::<4>(g), m03);
    let gc = _mm512_and_si512(_mm512_srli_epi16::<6>(g), m03);
    let bc4 = _mm512_and_si512(_mm512_srli_epi16::<4>(b), _mm512_set1_epi8(0x0c));
    let k = _mm512_xor_si512(
        _mm512_and_si512(b, _mm512_set1_epi8(0x30)),
        _mm512_shuffle_epi8(rot, _mm512_or_si512(bc4, gk)),
    );
    let c = _mm512_shuffle_epi8(cadd, _mm512_or_si512(bc4, gc));
    _mm512_or_si512(_mm512_or_si512(_mm512_and_si512(g, lo), k), c)
}

#[inline]
fn load(c: &Cube) -> __m128i {
    // SAFETY: a Cube is 16 readable bytes.
    unsafe { _mm_loadu_si128((c as *const Cube).cast()) }
}

#[inline]
fn store(v: __m128i) -> Cube {
    let mut c = Cube::SOLVED;
    // SAFETY: a Cube is 16 writable bytes, and every byte pattern produced by the
    // kernels from valid inputs is a valid state.
    unsafe { _mm_storeu_si128((&mut c as *mut Cube).cast(), v) };
    c
}

#[inline]
#[target_feature(enable = "ssse3")]
fn then_impl(a: &Cube, b: &Cube) -> Cube {
    store(then_x(load(a), load(b)))
}

#[inline]
#[target_feature(enable = "ssse3")]
fn expand_x_impl(c: &Cube, out: &mut [Cube; N_MOVES]) {
    let a = load(c);
    for (o, m) in out.iter_mut().zip(Move::cubes()) {
        *o = store(then_x(a, load(m)));
    }
}

#[inline]
#[target_feature(enable = "ssse3")]
fn then_many_x_impl(states: &mut [Cube], b: &Cube) {
    let bx = load(b);
    for s in states {
        *s = store(then_x(load(s), bx));
    }
}

impl Kernel for Ssse3 {
    const NAME: &'static str = "ssse3";

    #[inline(always)]
    fn enter<R, F: FnOnce() -> R>(self, f: F) -> R {
        // SAFETY: an `Ssse3` token exists only if SSSE3 was detected.
        unsafe { enter_ssse3(f) }
    }

    #[inline]
    fn then(self, a: &Cube, b: &Cube) -> Cube {
        // SAFETY: the token proves the CPU supports SSSE3.
        unsafe { then_impl(a, b) }
    }

    #[inline]
    fn expand(self, c: &Cube, out: &mut [Cube; N_MOVES]) {
        // SAFETY: as above.
        unsafe { expand_x_impl(c, out) }
    }

    #[inline]
    fn then_many(self, states: &mut [Cube], b: &Cube) {
        // SAFETY: as above.
        unsafe { then_many_x_impl(states, b) }
    }
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
fn expand_impl(c: &Cube, out: &mut [Cube; N_MOVES]) {
    const { assert!(N_MOVES.is_multiple_of(4)) };
    let a = _mm512_broadcast_i32x4(load(c));
    let moves = Move::cubes().as_ptr().cast::<__m512i>();
    let dst = out.as_mut_ptr().cast::<__m512i>();
    for i in 0..N_MOVES / 4 {
        // SAFETY: both arrays hold N_MOVES 16-byte states, so 64-byte block `i` is in
        // bounds.
        unsafe {
            let b = _mm512_loadu_si512(moves.add(i));
            _mm512_storeu_si512(dst.add(i), then_z(a, b));
        }
    }
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
fn then_batch_impl(a: &Cube, bs: &[Cube], out: &mut [Cube]) {
    let n = bs.len().min(out.len());
    let (bs, out) = (&bs[..n], &mut out[..n]);
    let ax = load(a);
    let az = _mm512_broadcast_i32x4(ax);
    let (b_chunks, b_rest) = bs.as_chunks::<4>();
    let (o_chunks, o_rest) = out.as_chunks_mut::<4>();
    for (b, o) in b_chunks.iter().zip(o_chunks) {
        // SAFETY: each chunk is four contiguous 16-byte states.
        unsafe {
            let bz = _mm512_loadu_si512(b.as_ptr().cast());
            _mm512_storeu_si512(o.as_mut_ptr().cast(), then_z(az, bz));
        }
    }
    for (b, o) in b_rest.iter().zip(o_rest) {
        *o = store(then_x(ax, load(b)));
    }
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
fn then_many_impl(states: &mut [Cube], b: &Cube) {
    let bx = load(b);
    let bz = _mm512_broadcast_i32x4(bx);
    let (chunks, rest) = states.as_chunks_mut::<4>();
    for chunk in chunks {
        let p = chunk.as_mut_ptr().cast::<__m512i>();
        // SAFETY: the chunk is four contiguous 16-byte states.
        unsafe { _mm512_storeu_si512(p, then_z(_mm512_loadu_si512(p), bz)) };
    }
    for s in rest {
        *s = store(then_x(load(s), bx));
    }
}

#[inline]
#[target_feature(enable = "bmi2")]
fn pext_impl(x: u64, mask: u64) -> u64 {
    _pext_u64(x, mask)
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,bmi2,popcnt")]
fn enter_avx512<R, F: FnOnce() -> R>(f: F) -> R {
    f()
}

#[inline]
#[target_feature(enable = "ssse3")]
fn enter_ssse3<R, F: FnOnce() -> R>(f: F) -> R {
    f()
}

impl Kernel for Avx512 {
    const NAME: &'static str = "avx512";
    const HAS_PEXT: bool = true;

    #[inline(always)]
    fn enter<R, F: FnOnce() -> R>(self, f: F) -> R {
        // SAFETY: an `Avx512` token exists only if these features were detected.
        unsafe { enter_avx512(f) }
    }

    #[inline(always)]
    fn avx512(self) -> Option<Avx512> {
        Some(self)
    }

    #[inline]
    fn then_batch(self, a: &Cube, bs: &[Cube], out: &mut [Cube]) {
        // SAFETY: an `Avx512` token exists only if these features were detected.
        unsafe { then_batch_impl(a, bs, out) }
    }

    #[inline]
    fn pext(self, x: u64, mask: u64) -> u64 {
        // SAFETY: an `Avx512` token exists only if BMI2 was detected.
        unsafe { pext_impl(x, mask) }
    }

    #[inline]
    fn then(self, a: &Cube, b: &Cube) -> Cube {
        // SAFETY: the token proves the CPU supports the required features.
        unsafe { then_impl(a, b) }
    }

    #[inline]
    fn expand(self, c: &Cube, out: &mut [Cube; N_MOVES]) {
        // SAFETY: as above.
        unsafe { expand_impl(c, out) }
    }

    #[inline]
    fn then_many(self, states: &mut [Cube], b: &Cube) {
        // SAFETY: as above.
        unsafe { then_many_impl(states, b) }
    }
}

/// Runs `f` with SSSE3 enabled, so its kernel calls inline.
///
/// # Safety
/// The CPU must support SSSE3 (guaranteed by the token).
#[target_feature(enable = "ssse3")]
pub(super) unsafe fn run_ssse3<F: WithKernel>(f: F, k: Ssse3) -> F::Output {
    f.run(k)
}

/// Runs `f` with AVX-512 enabled, so its kernel calls inline.
///
/// # Safety
/// The CPU must support AVX-512 F, BW and VL (guaranteed by the token).
#[target_feature(enable = "avx512f,avx512bw,avx512vl,bmi2,popcnt")]
pub(super) unsafe fn run_avx512<F: WithKernel>(f: F, k: Avx512) -> F::Output {
    f.run(k)
}
