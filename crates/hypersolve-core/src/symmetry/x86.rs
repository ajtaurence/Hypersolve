//! AVX-512 (with VBMI and VBMI2) class representatives: the same selection and result as
//! [`Cube::representative_scalar`], with conjugation done in vector registers.
//!
//! Conjugation computes, for each position `p` holding piece `h` with orientation
//! `o`, the orientation `α(p) ∘ o ∘ α(h)⁻¹` in S4 (`SymData::left`/`right`). S4 is
//! written as `K4 ⋊ S3`: element `k ∘ s` has code `4 s + k`, where `S3` fixes the
//! same axis as A4's C3 part, so the first three `s` are that C3 and an A4 index is
//! its own code. A product is then
//! `(k₁ s₁)(k₂ s₂) = (k₁ ⊕ s₁ k₂ s₁⁻¹)(s₁ s₂)`: two 64-entry byte lookups (`vpermb`).

use std::arch::x86_64::*;
use std::sync::LazyLock;

use super::{
    HASH_TABLES, KEY_TABLES, MIX, N_SYMMETRIES, Poses, RENORMALIZE, S4_TABLES, SYMMETRIES,
    finish_hash, s4_perm,
};
use crate::cube::Cube;
use crate::kernels::x86::then_x;

/// Per-frame vectors and the S4 product tables.
pub(super) struct Tables {
    /// Per frame: position map, its inverse, `left` codes by position, `right` codes by
    /// piece.
    frames: Box<[[[u8; 16]; 4]]>,
    /// `k` part of `s k s⁻¹`, by `4 s + k`.
    act: [u8; 64],
    /// `4 (s₁ s₂)`, by `8 s₁ + s₂`.
    s3mul: [u8; 64],
    /// The renormalizing action for the reference piece at `q` with orientation `o`,
    /// by `12 q + o`.
    renorm: Box<[Cube]>,
}

fn compose(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    b.map(|x| a[x as usize])
}

fn inverse(a: [u8; 4]) -> [u8; 4] {
    let mut r = [0; 4];
    for (i, &x) in a.iter().enumerate() {
        r[x as usize] = i as u8;
    }
    r
}

/// S4 codes: the decomposition of every S4 index, and the tables.
struct Codes {
    of_s4: [u8; 24],
    act: [u8; 64],
    s3mul: [u8; 64],
}

fn codes() -> Codes {
    let k4: Vec<[u8; 4]> = (0..4).map(s4_perm).collect();
    // C3 part of A4: indices 0, 4, 8; they fix one axis, and S3 is its stabilizer.
    let c3: Vec<[u8; 4]> = [0, 4, 8].iter().map(|&i| s4_perm(i)).collect();
    let fixed = (0..4).find(|&i| c3[1][i] == i as u8).unwrap();
    let mut s3 = c3.clone();
    s3.extend(
        (12..24)
            .map(s4_perm)
            .filter(|p| p[fixed] == fixed as u8)
            .collect::<Vec<_>>(),
    );
    assert_eq!(s3.len(), 6);
    let code = |x: [u8; 4]| -> u8 {
        for (si, &s) in s3.iter().enumerate() {
            let k = compose(x, inverse(s));
            if let Some(ki) = k4.iter().position(|&q| q == k) {
                return (4 * si + ki) as u8;
            }
        }
        unreachable!("K4 ⋊ S3 covers S4")
    };
    let of_s4: [u8; 24] = std::array::from_fn(|i| code(s4_perm(i as u8)));
    for (a, &c) in of_s4.iter().enumerate().take(12) {
        assert_eq!(c, a as u8, "A4 indices are their own codes");
    }
    let mut act = [0; 64];
    let mut s3mul = [0; 64];
    for (si, &s) in s3.iter().enumerate() {
        for (ki, &k) in k4.iter().enumerate() {
            let c = compose(compose(s, k), inverse(s));
            act[4 * si + ki] = k4.iter().position(|&q| q == c).unwrap() as u8;
        }
        for (ti, &t) in s3.iter().enumerate() {
            let st = compose(s, t);
            s3mul[8 * si + ti] = 4 * s3.iter().position(|&q| q == st).unwrap() as u8;
        }
    }
    // The product rule agrees with S4 multiplication.
    let mul = |x: u8, y: u8| {
        let k = (x & 3) ^ act[usize::from((x & 0x1c) | (y & 3))];
        s3mul[usize::from((x & 0x1c) << 1 | y >> 2)] | k
    };
    for a in 0..24 {
        for b in 0..24 {
            assert_eq!(
                mul(of_s4[a], of_s4[b]),
                of_s4[usize::from(S4_TABLES.mul[a][b])]
            );
        }
    }
    Codes { of_s4, act, s3mul }
}

static TABLES: LazyLock<Option<Tables>> = LazyLock::new(|| {
    let ok = crate::kernels::level() == crate::kernels::Level::Avx512
        && is_x86_feature_detected!("avx512vbmi")
        && is_x86_feature_detected!("avx512vbmi2");
    if !ok {
        return None;
    }
    let c = codes();
    let frames = (0..N_SYMMETRIES)
        .map(|f| {
            let d = &SYMMETRIES[f];
            let mut posinv = [0; 16];
            for (p, &q) in d.pos.iter().enumerate() {
                posinv[q as usize] = p as u8;
            }
            [
                d.pos,
                posinv,
                d.left.map(|x| c.of_s4[usize::from(x)]),
                d.right.map(|x| c.of_s4[usize::from(x)]),
            ]
        })
        .collect();
    let renorm = (0..16)
        .flat_map(|q| (0..12).map(move |o| RENORMALIZE[q][o].0))
        .collect();
    Some(Tables {
        frames,
        act: c.act,
        s3mul: c.s3mul,
        renorm,
    })
});

impl Tables {
    /// The tables, if the CPU has AVX-512 with VBMI and the kernel tier allows it.
    #[inline]
    pub(super) fn get() -> Option<&'static Tables> {
        TABLES.as_ref()
    }
}

#[inline(always)]
fn load(b: &[u8; 16]) -> __m128i {
    // SAFETY: 16 readable bytes.
    unsafe { _mm_loadu_si128(b.as_ptr().cast()) }
}

#[inline(always)]
fn load64(b: &[u8; 64]) -> __m512i {
    // SAFETY: 64 readable bytes.
    unsafe { _mm512_loadu_si512(b.as_ptr().cast()) }
}

/// Codes `x ∘ y` lane by lane.
#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi")]
fn mul(act: __m512i, s3mul: __m512i, x: __m128i, y: __m128i) -> __m128i {
    let lookup = |table: __m512i, i: __m128i| {
        _mm512_castsi512_si128(_mm512_permutexvar_epi8(_mm512_castsi128_si512(i), table))
    };
    let xs = _mm_and_si128(x, _mm_set1_epi8(0x1c));
    let ky = _mm_and_si128(y, _mm_set1_epi8(3));
    let k = _mm_xor_si128(
        _mm_and_si128(x, _mm_set1_epi8(3)),
        lookup(act, _mm_or_si128(xs, ky)),
    );
    let sy = _mm_and_si128(_mm_srli_epi16::<2>(y), _mm_set1_epi8(7));
    let s = lookup(s3mul, _mm_or_si128(_mm_add_epi8(xs, xs), sy));
    _mm_or_si128(s, k)
}

/// The image of `x` under frame `f`, as [`Cube::conjugate`] computes it.
#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,bmi1")]
pub(super) fn conjugate(t: &Tables, x: &Cube, f: u16) -> Cube {
    let fr = &t.frames[usize::from(f)];
    let (act, s3mul) = (load64(&t.act), load64(&t.s3mul));
    let lo = _mm_set1_epi8(0x0f);
    let xv = load(&x.bytes());
    let h = _mm_and_si128(xv, lo);
    let o = _mm_and_si128(_mm_srli_epi16::<4>(xv), lo);
    let right = _mm_shuffle_epi8(load(&fr[3]), h);
    let o2 = mul(act, s3mul, mul(act, s3mul, load(&fr[2]), o), right);
    let raw = _mm_or_si128(_mm_shuffle_epi8(load(&fr[0]), h), _mm_slli_epi16::<4>(o2));
    let out = _mm_shuffle_epi8(raw, load(&fr[1]));
    // Renormalize by where the reference piece landed.
    let q = _mm_cmpeq_epi8_mask(_mm_and_si128(out, lo), lo).trailing_zeros() as usize;
    let mut bytes = [0u8; 16];
    // SAFETY: 16 writable bytes.
    unsafe { _mm_storeu_si128(bytes.as_mut_ptr().cast(), out) };
    let action = &t.renorm[12 * q + usize::from(bytes[q] >> 4)];
    let mut c = Cube::SOLVED;
    // SAFETY: as above; the result is a valid state.
    unsafe {
        _mm_storeu_si128(
            (&mut c as *mut Cube).cast(),
            then_x(out, load(&action.bytes())),
        );
    }
    c
}

/// [`conjugate`] of every state in `xs`.
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,bmi1")]
pub(super) fn images(t: &Tables, xs: &[Cube], f: u16, out: &mut [Cube]) {
    for (x, y) in xs.iter().zip(out) {
        *y = conjugate(t, x, f);
    }
}

/// [`Cube::representative`] with vector conjugation.
///
/// # Safety
/// The CPU must support AVX-512 F, BW, VL and VBMI (guaranteed when [`Tables::get`]
/// returns the tables).
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,avx512vbmi2,bmi1,popcnt")]
pub(super) unsafe fn representative(c: &Cube, t: &Tables) -> Cube {
    let poses = poses(c);
    let pivots = best_opposites(&poses);
    let mut codes = [[0u8; 4]; 32];
    neighbor_codes(&poses, pivots, &mut codes);
    c.finish_representative(pivots, |k, _| codes[k], |z, f| conjugate(t, z, f).to_u128())
}

/// [`Poses::neighbor_codes`] for every pivot in `pivots`, in order, four pivots
/// (16 codes) per gather.
#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,avx512vbmi2")]
fn neighbor_codes(p: &Poses, pivots: u32, out: &mut [[u8; 4]; 32]) {
    const PARITY: [u8; 16] = [0, 1, 1, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 1, 1, 0];
    let table = &KEY_TABLES.neighbor;
    let wide = |v: &[[u8; 16]; 2]| {
        // SAFETY: 32 readable bytes.
        _mm512_castsi256_si512(unsafe { _mm256_loadu_si256(v.as_ptr().cast()) })
    };
    let (place, ori) = (wide(&p.place), wide(&p.ori));
    let lookup = |table: __m512i, i: __m128i| {
        _mm512_castsi512_si128(_mm512_permutexvar_epi8(_mm512_castsi128_si512(i), table))
    };
    let parity = load(&PARITY);
    let lo = _mm_set1_epi8(0x0f);
    // The pivot ids in order, then lane `j` of a group takes pivot `j / 4`, axis `j % 4`.
    let iota32: [u8; 32] = std::array::from_fn(|i| i as u8);
    // SAFETY: 32 readable bytes.
    let iota = _mm512_castsi256_si512(unsafe { _mm256_loadu_si256(iota32.as_ptr().cast()) });
    let ids = _mm512_maskz_compress_epi8(u64::from(pivots), iota);
    let axis = load(&std::array::from_fn(|j| (j & 3) as u8));
    let bit = load(&std::array::from_fn(|j| 1 << (j & 3)));
    let n = pivots.count_ones() as usize;
    for group in 0..n.div_ceil(4) {
        let pick = load(&std::array::from_fn(|j| (4 * group + j / 4) as u8));
        let a = lookup(ids, pick);
        let b = _mm_xor_si128(a, bit);
        let (pa, pb) = (lookup(place, a), lookup(place, b));
        let (oa, ob) = (lookup(ori, a), lookup(ori, b));
        let par_a = _mm_shuffle_epi8(parity, _mm_and_si128(a, lo));
        let pars = _mm_or_si128(_mm_add_epi8(par_a, par_a), _mm_shuffle_epi8(parity, pa));
        // `neighbor_index`: (parities << 6 | axis << 4 | pa ^ pb) * 144 + 12 oa + ob.
        let high = _mm_or_si128(
            _mm_or_si128(_mm_slli_epi16::<6>(pars), _mm_slli_epi16::<4>(axis)),
            _mm_xor_si128(pa, pb),
        );
        let w = _mm256_cvtepu8_epi16;
        let index = _mm256_add_epi16(
            _mm256_add_epi16(
                _mm256_mullo_epi16(w(high), _mm256_set1_epi16(144)),
                _mm256_mullo_epi16(w(oa), _mm256_set1_epi16(12)),
            ),
            w(ob),
        );
        let mut indices = [0u16; 16];
        // SAFETY: 32 writable bytes.
        unsafe { _mm256_storeu_si256(indices.as_mut_ptr().cast(), index) };
        for (j, &x) in indices.iter().enumerate().take(4 * (n - 4 * group).min(4)) {
            out[4 * group + j / 4][j % 4] = table[usize::from(x)];
        }
    }
}

/// [`Cube::poses`] with vector operations. In the inverse (z = 1), piece `p` is where
/// the state's byte `p` says. In the state (z = 0), the position of each piece comes
/// from comparing every byte with every piece and compressing the matches.
#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,avx512vbmi2")]
fn poses(c: &Cube) -> Poses {
    let lo = _mm_set1_epi8(0x0f);
    let x = load(&c.bytes());
    let piece = _mm_and_si128(x, lo);
    let o = _mm_and_si128(_mm_srli_epi16::<4>(x), lo);
    let inv = load(&std::array::from_fn(|i| {
        if i < 12 { crate::a4::INV[i] } else { 0 }
    }));
    let all = _mm512_broadcast_i32x4(piece);
    let iota = _mm512_broadcast_i32x4(load(&std::array::from_fn(|i| i as u8)));
    let mut place0 = [0u32; 4];
    for (g, out) in place0.iter_mut().enumerate() {
        // Lanes 16 j .. 16 j + 16 look for piece 4 g + j.
        let wanted = _mm512_set_epi32(
            0x0101_0101 * (4 * g as i32 + 3),
            0x0101_0101 * (4 * g as i32 + 3),
            0x0101_0101 * (4 * g as i32 + 3),
            0x0101_0101 * (4 * g as i32 + 3),
            0x0101_0101 * (4 * g as i32 + 2),
            0x0101_0101 * (4 * g as i32 + 2),
            0x0101_0101 * (4 * g as i32 + 2),
            0x0101_0101 * (4 * g as i32 + 2),
            0x0101_0101 * (4 * g as i32 + 1),
            0x0101_0101 * (4 * g as i32 + 1),
            0x0101_0101 * (4 * g as i32 + 1),
            0x0101_0101 * (4 * g as i32 + 1),
            0x0101_0101 * (4 * g as i32),
            0x0101_0101 * (4 * g as i32),
            0x0101_0101 * (4 * g as i32),
            0x0101_0101 * (4 * g as i32),
        );
        let found = _mm512_cmpeq_epi8_mask(all, wanted);
        *out = _mm512_cvtsi512_si32(_mm512_maskz_compress_epi8(found, iota)) as u32;
    }
    // SAFETY: `place0` is 16 bytes.
    let place0 = unsafe { _mm_loadu_si128(place0.as_ptr().cast()) };
    let ori0 = _mm_shuffle_epi8(o, place0);
    let ori1 = _mm_shuffle_epi8(inv, o);
    let mut p = Poses {
        place: [[0; 16]; 2],
        ori: [[0; 16]; 2],
    };
    // SAFETY: each row is 16 writable bytes.
    unsafe {
        _mm_storeu_si128(p.place[0].as_mut_ptr().cast(), place0);
        _mm_storeu_si128(p.place[1].as_mut_ptr().cast(), piece);
        _mm_storeu_si128(p.ori[0].as_mut_ptr().cast(), ori0);
        _mm_storeu_si128(p.ori[1].as_mut_ptr().cast(), ori1);
    }
    p
}

/// [`Poses::best_opposites`] for all 32 pivots at once: indices in 16-bit lanes, two
/// 16-lane gathers, a vector minimum.
#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
fn best_opposites(p: &Poses) -> u32 {
    const PARITY: [u8; 16] = [0, 1, 1, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 1, 1, 0];
    let table = &KEY_TABLES.opposite;
    // SAFETY: `place` and `ori` are 32 contiguous bytes each.
    let (place, ori) = unsafe {
        (
            _mm256_loadu_si256(p.place.as_ptr().cast()),
            _mm256_loadu_si256(p.ori.as_ptr().cast()),
        )
    };
    let parity = _mm256_broadcastsi128_si256(load(&PARITY));
    let reverse = _mm256_broadcastsi128_si256(load(&std::array::from_fn(|i| 15 - i as u8)));
    let iota = _mm256_broadcastsi128_si256(load(&std::array::from_fn(|i| i as u8)));
    // Lane `16 z + a`: piece `a` and its opposite `a ^ 15`.
    let place_b = _mm256_shuffle_epi8(place, reverse);
    let ori_b = _mm256_shuffle_epi8(ori, reverse);
    let par_a = _mm256_shuffle_epi8(parity, iota);
    let pars = _mm256_or_si256(
        _mm256_add_epi8(par_a, par_a),
        _mm256_shuffle_epi8(parity, place),
    );
    // `opposite_index`: (parities << 4 | pa ^ pb) * 144 + 12 oa + ob, below 2^14.
    let high = _mm256_or_si256(
        _mm256_slli_epi16::<4>(pars),
        _mm256_xor_si256(place, place_b),
    );
    let w = _mm512_cvtepu8_epi16;
    let index = _mm512_add_epi16(
        _mm512_add_epi16(
            _mm512_mullo_epi16(w(high), _mm512_set1_epi16(144)),
            _mm512_mullo_epi16(w(ori), _mm512_set1_epi16(12)),
        ),
        w(ori_b),
    );
    // Scalar loads beat gathers on Zen 4.
    let mut indices = [0u16; 32];
    // SAFETY: 64 writable bytes.
    unsafe { _mm512_storeu_si512(indices.as_mut_ptr().cast(), index) };
    let codes: [u8; 32] = std::array::from_fn(|i| table[usize::from(indices[i])]);
    // SAFETY: 32 readable bytes.
    let codes = unsafe { _mm256_loadu_si256(codes.as_ptr().cast()) };
    // Horizontal minimum, then the lanes holding it.
    let mut m = _mm256_min_epu8(codes, _mm256_permute2x128_si256::<1>(codes, codes));
    m = _mm256_min_epu8(m, _mm256_shuffle_epi32::<0b01_00_11_10>(m));
    m = _mm256_min_epu8(m, _mm256_shuffle_epi32::<0b10_11_00_01>(m));
    m = _mm256_min_epu8(m, _mm256_srli_epi32::<16>(m));
    m = _mm256_min_epu8(m, _mm256_srli_epi16::<8>(m));
    let best = _mm256_set1_epi8(_mm256_extract_epi8::<0>(m) as i8);
    _mm256_cmpeq_epi8_mask(codes, best)
}

/// [`Cube::class_hash`] with vector operations (the same result), once for each entry of
/// `cuts`: without the pairs whose positions differ in its first part, and in the inverse,
/// those outside its second. See [`Cube::cell_hash`].
///
/// # Safety
/// As for [`representative`].
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,avx512vbmi2,bmi1,popcnt")]
pub(super) unsafe fn hashes<const N: usize>(c: &Cube, cuts: [(u8, u64); N]) -> [u64; N] {
    const PARITY: [u8; 16] = [0, 1, 1, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 1, 1, 0];
    // Byte `4 a + i` of these picks piece `a`, and its neighbor along axis `i`.
    const PIVOT: [u8; 64] = {
        let mut r = [0; 64];
        let mut i = 0;
        while i < 64 {
            r[i] = i as u8 / 4;
            i += 1;
        }
        r
    };
    const NEIGHBOR: [u8; 64] = {
        let mut r = PIVOT;
        let mut i = 0;
        while i < 64 {
            r[i] ^= 1 << (i % 4);
            i += 1;
        }
        r
    };
    const AXIS: [u8; 64] = {
        let mut r = [0; 64];
        let mut i = 0;
        while i < 64 {
            r[i] = (i as u8 % 4) << 5;
            i += 1;
        }
        r
    };
    let t = &*HASH_TABLES;
    let lo = _mm_set1_epi8(0x0f);
    let x = load(&c.bytes());
    let piece = _mm_and_si128(x, lo);
    let place = positions(piece);
    // Frames by position. In the inverse state, positions are homes, pieces are places,
    // and frames are inverted.
    let narrow = |table: &[u8; 64], i: __m128i| {
        _mm512_castsi512_si128(_mm512_permutexvar_epi8(
            _mm512_castsi128_si512(i),
            load64(table),
        ))
    };
    let parity = load(&PARITY);
    let odd_position = _mm_slli_epi16::<5>(parity);
    let odd_home = _mm_slli_epi16::<4>(_mm_shuffle_epi8(parity, piece));
    let o = _mm_and_si128(_mm_srli_epi16::<4>(x), lo);
    let frame = narrow(
        &t.frame,
        _mm_or_si128(_mm_or_si128(odd_position, odd_home), o),
    );
    let inverse = narrow(&t.inverse, frame);

    let wide = _mm512_castsi128_si512;
    let pick = |i: __m512i, v: __m128i| _mm512_permutexvar_epi8(i, wide(v));
    let (pivot, neighbor) = (load64(&PIVOT), load64(&NEIGHBOR));
    let table = |v: &[u8; 128]| {
        let (a, b) = v.split_at(64);
        (
            load64(a.try_into().expect("64 bytes")),
            load64(b.try_into().expect("64 bytes")),
        )
    };
    let look = |t: (__m512i, __m512i), i: __m512i| _mm512_permutex2var_epi8(t.0, i, t.1);
    let (standard, low, high, value) = (
        table(&t.standard),
        table(&t.low),
        table(&t.high),
        table(&t.value),
    );
    let (act, s3mul, axis) = (load64(&t.act), load64(&t.s3mul), load64(&AXIS));
    let all = |b: u8| _mm512_set1_epi8(b as i8);
    let mul = |x: __m512i, y: __m512i| {
        let xs = _mm512_and_si512(x, all(0x1c));
        let k = _mm512_permutexvar_epi8(_mm512_or_si512(xs, _mm512_and_si512(y, all(3))), act);
        let ys = _mm512_and_si512(_mm512_srli_epi16::<2>(y), all(7));
        let s = _mm512_permutexvar_epi8(_mm512_or_si512(_mm512_add_epi8(xs, xs), ys), s3mul);
        // s | (k ^ (x & 3)), whose bits don't overlap.
        _mm512_xor_si512(_mm512_xor_si512(s, k), _mm512_and_si512(x, all(3)))
    };
    let ones = _mm512_set1_epi16(1);
    let mut sums = [[_mm512_setzero_si512(); 2]; N];
    for (inverted, place, frame, inverse) in [
        (
            false,
            place,
            _mm_shuffle_epi8(frame, place),
            _mm_shuffle_epi8(inverse, place),
        ),
        (true, piece, inverse, frame),
    ] {
        let ai = pick(pivot, inverse);
        let r = mul(ai, pick(neighbor, frame));
        let d = _mm512_xor_si512(pick(pivot, place), pick(neighbor, place));
        let form = look(standard, _mm512_or_si512(axis, r));
        let p = _mm512_slli_epi16::<2>(mul(_mm512_and_si512(form, all(31)), ai));
        let u = _mm512_xor_si512(
            look(low, _mm512_or_si512(p, _mm512_and_si512(d, all(3)))),
            look(
                high,
                _mm512_or_si512(p, _mm512_and_si512(_mm512_srli_epi16::<2>(d), all(3))),
            ),
        );
        let form = _mm512_and_si512(_mm512_srli_epi16::<1>(form), all(0x70));
        let values = look(value, _mm512_or_si512(form, u));
        for (&(cut, lanes), sum) in cuts.iter().zip(&mut sums) {
            let keep = if inverted {
                lanes
            } else {
                _mm512_testn_epi8_mask(d, all(cut))
            };
            let v = _mm512_maskz_mov_epi8(keep, values);
            let linear = _mm512_madd_epi16(_mm512_maddubs_epi16(v, all(1)), ones);
            let square = _mm512_madd_epi16(_mm512_maddubs_epi16(v, v), ones);

            let k = |v: u32| _mm512_set1_epi32(v as i32);
            let x = _mm512_xor_si512(_mm512_slli_epi32::<10>(square), linear);
            let mut h = _mm512_mullo_epi32(x, k(MIX[0]));
            h = _mm512_xor_si512(h, _mm512_srli_epi32::<15>(h));
            for (m, s) in MIX[1..].iter().zip(sum) {
                h = _mm512_mullo_epi32(h, k(*m));
                h = _mm512_xor_si512(h, _mm512_srli_epi32::<14>(h));
                *s = _mm512_add_epi32(*s, h);
            }
        }
    }
    sums.map(|sum| {
        let [a, b] = sum.map(|s| _mm512_reduce_add_epi32(s) as u32);
        finish_hash(a, b)
    })
}

/// The position of each piece, from the piece at each position.
#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
fn positions(piece: __m128i) -> __m128i {
    // Lane `p` has the bit of the piece at `p`. Merging the lanes whose position has bit
    // `i` gives the pieces whose position has bit `i`.
    let bits = _mm256_sllv_epi16(_mm256_set1_epi16(1), _mm256_cvtepu8_epi16(piece));
    let bit = |lanes: u16, value: i8| {
        let pieces = _mm256_mask_reduce_or_epi16(lanes, bits) as u16;
        _mm_maskz_set1_epi8(pieces, value)
    };
    _mm_or_si128(
        _mm_or_si128(bit(0xaaaa, 1), bit(0xcccc, 2)),
        _mm_or_si128(bit(0xf0f0, 4), bit(0xff00, 8)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symmetry::Symmetry;
    use rand::SeedableRng;

    #[test]
    fn vector_opposite_codes_match_scalar() {
        if Tables::get().is_none() {
            return;
        }
        let mut rng = rand::rngs::StdRng::seed_from_u64(10);
        for _ in 0..5000 {
            let c = Cube::random(&mut rng);
            let p = c.poses();
            // SAFETY: the tables exist, so the CPU has the features.
            let v = unsafe { poses(&c) };
            assert_eq!((v.place, v.ori), (p.place, p.ori));
            // SAFETY: as above.
            let pivots = unsafe { best_opposites(&p) };
            assert_eq!(pivots, p.best_opposites());
            // All pivots, to cover every group size.
            for mask in [pivots, u32::MAX, 0x8000_0001] {
                let mut codes = [[0u8; 4]; 32];
                // SAFETY: as above.
                unsafe { neighbor_codes(&p, mask, &mut codes) };
                let mut m = mask;
                let mut k = 0;
                while m != 0 {
                    let i = m.trailing_zeros() as usize;
                    m &= m - 1;
                    assert_eq!(codes[k], p.neighbor_codes(i));
                    k += 1;
                }
            }
        }
    }

    #[test]
    fn vector_class_hash_matches_scalar() {
        if Tables::get().is_none() {
            return;
        }
        let mut rng = rand::rngs::StdRng::seed_from_u64(12);
        for _ in 0..5000 {
            let c = Cube::random(&mut rng);
            // SAFETY: the tables exist, so the CPU has the features.
            let vector = unsafe { hashes(&c, [(0, u64::MAX)]) };
            assert_eq!(vector, [c.class_hash_scalar()]);
        }
    }

    #[test]
    fn vector_conjugation_matches_scalar() {
        let Some(t) = Tables::get() else {
            eprintln!("skipped: no AVX-512 VBMI");
            return;
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(9);
        for _ in 0..20 {
            let x = Cube::random(&mut rng);
            for f in 0..N_SYMMETRIES as u16 {
                // SAFETY: the tables exist, so the CPU has the features.
                let v = unsafe { conjugate(t, &x, f) };
                assert_eq!(v, x.conjugate(Symmetry(f)).0, "frame {f}");
            }
        }
    }
}
