//! Every kernel agrees exactly with the scalar reference.

use hypersolve_core::kernels::{self, Kernel, Level, Scalar, WithKernel};
use hypersolve_core::{Cube, Move, N_MOVES};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

fn check<K: Kernel>(k: K) {
    let mut rng = StdRng::seed_from_u64(3);
    let states: Vec<Cube> = (0..2000).map(|_| Cube::random(&mut rng)).collect();
    for pair in states.windows(2) {
        assert_eq!(
            k.then(&pair[0], &pair[1]),
            Scalar.then(&pair[0], &pair[1]),
            "{}",
            K::NAME
        );
    }
    for c in states.iter().take(300) {
        let mut fast = [Cube::SOLVED; N_MOVES];
        let mut slow = [Cube::SOLVED; N_MOVES];
        k.expand(c, &mut fast);
        Scalar.expand(c, &mut slow);
        assert_eq!(fast, slow, "{}", K::NAME);
        for m in Move::all() {
            assert_eq!(fast[m.index()], c.apply(m));
        }
    }
    for len in 0..13 {
        let b = Cube::random(&mut rng);
        let start = rng.random_range(0..states.len() - len);
        let mut fast = states[start..start + len].to_vec();
        let mut slow = fast.clone();
        k.then_many(&mut fast, &b);
        Scalar.then_many(&mut slow, &b);
        assert_eq!(fast, slow, "{} len {len}", K::NAME);
    }
}

#[test]
fn scalar_matches_cube_then() {
    check(Scalar);
}

#[cfg(target_arch = "x86_64")]
#[test]
fn ssse3_matches_scalar() {
    match kernels::Ssse3::detect() {
        Some(k) => check(k),
        None => eprintln!("skipping: no SSSE3 on this CPU"),
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn avx512_matches_scalar() {
    match kernels::Avx512::detect() {
        Some(k) => check(k),
        None => eprintln!("skipping: no AVX-512 on this CPU"),
    }
}

#[test]
fn dispatch_runs_selected_kernel() {
    struct Name;
    impl WithKernel for Name {
        type Output = &'static str;
        fn run<K: Kernel>(self, _: K) -> &'static str {
            K::NAME
        }
    }
    let name = kernels::dispatch(Name);
    let expected = match kernels::level() {
        Level::Scalar => "scalar",
        Level::Ssse3 => "ssse3",
        Level::Avx512 => "avx512",
    };
    assert_eq!(name, expected);
    assert!(kernels::level() <= Level::detect());
    if std::env::var("HYPERSOLVE_FORCE_SCALAR").is_ok_and(|v| v != "0") {
        assert_eq!(kernels::level(), Level::Scalar);
    }
    if let Some(cap) = std::env::var("HYPERSOLVE_KERNEL")
        .ok()
        .and_then(|n| Level::from_name(&n))
    {
        assert!(kernels::level() <= cap);
    }
}
