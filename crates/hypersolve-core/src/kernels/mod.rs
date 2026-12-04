//! Hot-loop kernels, chosen at runtime: AVX-512, else SSSE3 (practically every x86-64
//! CPU), else portable scalar.
//!
//! Code that wants the fast path is written once, generically over [`Kernel`], and
//! entered through [`dispatch`]. Dispatch compiles the AVX-512 instantiation inside a
//! `#[target_feature]` function, so kernel calls inline into it. Code that does not
//! inline into it (recursion, calls through `dyn`) loses the features; wrap such
//! bodies in [`Kernel::enter`]. Measured cost of forgetting: 2× on the solver's
//! phase-2 inner loop.
//!
//! Set `HYPERSOLVE_KERNEL=scalar|ssse3|avx512` to cap the tier used (tests run each),
//! or `HYPERSOLVE_FORCE_SCALAR=1` as a shorthand for `scalar`.

use std::fmt;
use std::sync::OnceLock;

use crate::cube::Cube;
use crate::moves::{Move, N_MOVES};

mod scalar;
#[cfg(target_arch = "x86_64")]
pub(crate) mod x86;

pub use scalar::Scalar;
#[cfg(target_arch = "x86_64")]
pub use x86::{Avx512, Ssse3};

/// Operations on states with interchangeable implementations.
///
/// Every implementation must agree exactly with [`Scalar`] (and with [`Cube::then`]).
pub trait Kernel: Copy + Send + Sync + fmt::Debug + 'static {
    /// Name for logs and benchmarks.
    const NAME: &'static str;

    /// `a` then `b`; see [`Cube::then`].
    fn then(self, a: &Cube, b: &Cube) -> Cube;

    /// Applies a generator.
    #[inline]
    fn apply(self, c: &Cube, m: Move) -> Cube {
        self.then(c, m.cube())
    }

    /// All 92 children: `out[i]` is `c` with generator `i` applied.
    fn expand(self, c: &Cube, out: &mut [Cube; N_MOVES]);

    /// Replaces every state `s` with `s.then(b)`.
    fn then_many(self, states: &mut [Cube], b: &Cube);

    /// `out[i] = a.then(bs[i])` for `i < min(bs.len(), out.len())`.
    #[inline]
    fn then_batch(self, a: &Cube, bs: &[Cube], out: &mut [Cube]) {
        for (o, b) in out.iter_mut().zip(bs) {
            *o = self.then(a, b);
        }
    }

    /// This kernel as an AVX-512 token, if it is one, so generic code can take an
    /// explicit SIMD path (the branch is resolved at compile time).
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn avx512(self) -> Option<Avx512> {
        None
    }

    /// Runs `f` compiled with this tier's target features.
    ///
    /// [`dispatch`] only enables the features for code that inlines into it; a
    /// recursive search cannot fully inline, so each recursive step should go
    /// through `enter` to keep its body (and the kernel calls in it) on the fast path.
    /// Mark the closure `#[inline(always)]`: a large recursive body is otherwise
    /// left out of line, without the features (measured 372 → 420 Mnodes/s).
    ///
    /// ```ignore
    /// k.enter(#[inline(always)] || self.step_body(c, depth))
    /// ```
    #[inline(always)]
    fn enter<R, F: FnOnce() -> R>(self, f: F) -> R {
        f()
    }

    /// Whether [`Kernel::pext`] is a single fast instruction (BMI2) rather than a
    /// software loop; callers should pick another method when it is not.
    const HAS_PEXT: bool = false;

    /// Parallel bit extract: the bits of `x` selected by `mask`, packed to the bottom.
    #[inline]
    fn pext(self, x: u64, mut mask: u64) -> u64 {
        let mut out = 0;
        let mut bit = 1;
        while mask != 0 {
            let low = mask & mask.wrapping_neg();
            if x & low != 0 {
                out |= bit;
            }
            bit <<= 1;
            mask &= mask - 1;
        }
        out
    }
}

/// A kernel tier, ordered from slowest to fastest.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Scalar,
    Ssse3,
    Avx512,
}

impl Level {
    /// The fastest tier this CPU supports.
    pub fn detect() -> Level {
        #[cfg(target_arch = "x86_64")]
        {
            if Avx512::detect().is_some() {
                return Level::Avx512;
            }
            if Ssse3::detect().is_some() {
                return Level::Ssse3;
            }
        }
        Level::Scalar
    }

    /// Parses `scalar`, `ssse3` or `avx512` (case-insensitive).
    pub fn from_name(name: &str) -> Option<Level> {
        match name.to_ascii_lowercase().as_str() {
            "scalar" => Some(Level::Scalar),
            "ssse3" => Some(Level::Ssse3),
            "avx512" => Some(Level::Avx512),
            _ => None,
        }
    }
}

/// The tier in use: the fastest supported, capped by `HYPERSOLVE_KERNEL` or
/// `HYPERSOLVE_FORCE_SCALAR` (to anything but `0`). Decided once.
pub fn level() -> Level {
    static LEVEL: OnceLock<Level> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let mut level = Level::detect();
        if std::env::var("HYPERSOLVE_FORCE_SCALAR").is_ok_and(|v| v != "0") {
            level = Level::Scalar;
        }
        if let Ok(name) = std::env::var("HYPERSOLVE_KERNEL")
            && !name.is_empty()
        {
            let cap = Level::from_name(&name).unwrap_or_else(|| {
                panic!("HYPERSOLVE_KERNEL={name}: expected scalar, ssse3 or avx512")
            });
            level = level.min(cap);
        }
        level
    })
}

/// A computation generic over the kernel, for [`dispatch`].
pub trait WithKernel {
    type Output;
    fn run<K: Kernel>(self, kernel: K) -> Self::Output;
}

/// Runs `f` with the kernel chosen by [`level`].
pub fn dispatch<F: WithKernel>(f: F) -> F::Output {
    match level() {
        Level::Scalar => f.run(Scalar),
        #[cfg(target_arch = "x86_64")]
        Level::Ssse3 => {
            let k = Ssse3::detect().expect("level() checked SSSE3 support");
            // SAFETY: `k` exists, so the CPU supports the features `run_ssse3` enables.
            unsafe { x86::run_ssse3(f, k) }
        }
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 => {
            let k = Avx512::detect().expect("level() checked AVX-512 support");
            // SAFETY: `k` exists, so the CPU supports the features `run_avx512` enables.
            unsafe { x86::run_avx512(f, k) }
        }
        #[cfg(not(target_arch = "x86_64"))]
        Level::Ssse3 | Level::Avx512 => unreachable!(),
    }
}
