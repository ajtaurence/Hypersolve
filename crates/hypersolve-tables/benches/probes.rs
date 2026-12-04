//! Probe costs: fuse filters in and out of cache, and packed table lookups.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use hypersolve_tables::filter::{FuseFilter, Width};

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn filters(c: &mut Criterion) {
    let mut g = c.benchmark_group("fuse_contains");
    const BATCH: u64 = 4096;
    g.throughput(Throughput::Elements(BATCH));
    // 1M keys fit in L2/L3; 64M keys (72 MB at 8 bits) do not.
    for n in [1u64 << 20, 1 << 26] {
        for width in [Width::W8, Width::W16] {
            let f = FuseFilter::build((0..n).map(splitmix).collect(), width);
            let mut q = 0u64;
            g.bench_function(BenchmarkId::new(format!("{width:?}"), n), |b| {
                b.iter(|| {
                    let mut hits = 0;
                    for _ in 0..BATCH {
                        q = q.wrapping_add(1);
                        hits += usize::from(f.contains(splitmix(q ^ 1 << 63)));
                    }
                    black_box(hits)
                })
            });
        }
    }
    g.finish();
}

criterion_group!(benches, filters);
criterion_main!(benches);
