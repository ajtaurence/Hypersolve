//! Hot-loop kernels, chosen at runtime: AVX-512, else SSSE3 (practically every x86-64
//! CPU), else portable scalar.
//!
//! Code that wants the fast path is written once, generically over [`Kernel`], and
//! entered through [`dispatch`]. Dispatch compiles the AVX-512 instantiation inside a
//! `#[target_feature]` function, so kernel calls inline into it.
//!
//! Set `HYPERSOLVE_KERNEL=scalar|ssse3|avx512` to cap the tier used (tests run each),
//! or `HYPERSOLVE_FORCE_SCALAR=1` as a shorthand for `scalar`.

use std::fmt;
use std::sync::OnceLock;

use crate::cube::Cube;
use crate::moves::{Move, N_MOVES};

mod scalar;
#[cfg(target_arch = "x86_64")]
mod x86;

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
