use criterion::{BenchmarkId, Criterion, Throughput, black_box, criterion_group, criterion_main};
use hypersolve_core::kernels::{Kernel, Scalar};
use hypersolve_core::{Cube, Move, N_MOVES, Symmetry};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

fn kernels(c: &mut Criterion) {
    let mut rng = StdRng::seed_from_u64(7);
    let states: Vec<Cube> = (0..1024).map(|_| Cube::random(&mut rng)).collect();
    let moves: Vec<Move> = (0..4096)
        .map(|_| Move::new(rng.random_range(0..92)).unwrap())
        .collect();

    fn run<K: Kernel>(c: &mut Criterion, k: K, states: &[Cube], moves: &[Move]) {
        // Latency: a dependent chain of moves, as in depth-first search.
        let mut g = c.benchmark_group("apply_chain");
        g.throughput(Throughput::Elements(moves.len() as u64));
        g.bench_function(K::NAME, |b| {
            b.iter(|| {
                let mut s = states[0];
                for &m in moves {
                    s = k.apply(&s, m);
                }
                black_box(s)
            })
        });
        g.finish();

        // Throughput: all 92 children of each state.
        let mut g = c.benchmark_group("expand");
        g.throughput(Throughput::Elements((states.len() * N_MOVES) as u64));
        g.bench_function(K::NAME, |b| {
            let mut out = [Cube::SOLVED; N_MOVES];
            b.iter(|| {
                for s in states {
                    k.expand(s, &mut out);
                    black_box(&out);
                }
            })
        });
        g.finish();

        // Throughput: one move applied to a batch of states.
        let mut g = c.benchmark_group("then_many");
        g.throughput(Throughput::Elements(states.len() as u64));
        g.bench_function(K::NAME, |b| {
            let mut batch = states.to_vec();
            b.iter(|| {
                k.then_many(&mut batch, Move::new(5).unwrap().cube());
                black_box(&batch);
            })
        });
        g.finish();
    }

    run(c, Scalar, &states, &moves);
    #[cfg(target_arch = "x86_64")]
    {
        use hypersolve_core::kernels::{Avx512, Ssse3};
        // Kernels are called from target_feature functions so they inline, as
        // `kernels::dispatch` does.
        #[target_feature(enable = "ssse3")]
        fn run_ssse3(c: &mut Criterion, k: Ssse3, s: &[Cube], m: &[Move]) {
            run(c, k, s, m)
        }
        #[target_feature(enable = "avx512f,avx512bw,avx512vl,bmi1,bmi2,popcnt")]
        fn run_avx512(c: &mut Criterion, k: Avx512, s: &[Cube], m: &[Move]) {
            run(c, k, s, m)
        }
        if let Some(k) = Ssse3::detect() {
            // SAFETY: the token proves SSSE3 support.
            unsafe { run_ssse3(c, k, &states, &moves) };
        }
        if let Some(k) = Avx512::detect() {
            // SAFETY: the token proves AVX-512 support.
            unsafe { run_avx512(c, k, &states, &moves) };
        }
    }

    let mut g = c.benchmark_group("symmetry");
    g.bench_function(BenchmarkId::new("conjugate", "384 frames"), |b| {
        let syms: Vec<Symmetry> = Symmetry::all().collect();
        b.iter(|| {
            for &s in &syms {
                black_box(states[1].conjugate(s));
            }
        })
    });
    g.bench_function("canonical", |b| b.iter(|| black_box(states[2].canonical())));
    g.bench_function("representative", |b| {
        b.iter(|| {
            for c in &states[..16] {
                black_box(c.representative());
            }
        })
    });
    g.bench_function("representative scalar", |b| {
        b.iter(|| {
            for c in &states[..16] {
                black_box(c.representative_scalar());
            }
        })
    });
    g.finish();
}

criterion_group!(benches, kernels);
criterion_main!(benches);
