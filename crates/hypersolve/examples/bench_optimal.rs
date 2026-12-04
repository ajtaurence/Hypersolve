//! Optimal-solver benchmark.
//!
//! `cargo run --release -p hypersolve --example bench_optimal -- [max scramble] [per length] [bound seconds]`
//!
//! Solves random scrambles of 1..=max moves optimally and groups them by distance,
//! then reports the lower bound proven on random states within the time limit.

use std::time::Duration;

use hypersolve::{OptimalOptions, OptimalSolver, OptimalTables};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::{Rng, SeedableRng};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let max: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(9);
    let per: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
    let secs: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10.0);

    let t0 = std::time::Instant::now();
    let solver = OptimalSolver::new(
        OptimalTables::load(&TableStore::default(), BuildOptions::default()).unwrap(),
    );
    eprintln!(
        "tables: {} MB in {:.1?}",
        solver.tables().bytes() >> 20,
        t0.elapsed()
    );

    let all: Vec<Move> = Move::all().collect();
    let mut rng = rand::rngs::StdRng::seed_from_u64(0x0b7);
    // (count, nodes, seconds, max seconds) per distance.
    let mut rows = vec![(0u32, 0f64, 0f64, 0f64); 32];
    for n in 1..=max {
        for _ in 0..per {
            let mut c = Cube::SOLVED;
            for _ in 0..n {
                c = c.apply(all[rng.random_range(0..92)]);
            }
            let r = solver.solve(&c, &OptimalOptions::default());
            let d = r.solutions[0].len();
            let secs = r.elapsed.as_secs_f64();
            let row = &mut rows[d];
            row.0 += 1;
            row.1 += r.nodes as f64;
            row.2 += secs;
            row.3 = row.3.max(secs);
        }
    }
    println!("distance | states | mean nodes | mean time | max time");
    for (d, &(n, nodes, secs, worst)) in rows.iter().enumerate().filter(|(_, r)| r.0 > 0) {
        let n = f64::from(n);
        println!(
            "{d:8} | {n:6} | {:10.3e} | {:8.3} s | {worst:.3} s",
            nodes / n,
            secs / n
        );
    }

    let options = OptimalOptions {
        time_limit: Some(Duration::from_secs_f64(secs)),
        ..OptimalOptions::default()
    };
    let mut bounds = Vec::new();
    for _ in 0..4 {
        let c = Cube::random(&mut rng);
        let r = solver.solve(&c, &options);
        bounds.push(r.lower_bound);
        eprintln!(
            "random state: distance ≥ {} after {:.1?} ({:.2e} nodes)",
            r.lower_bound, r.elapsed, r.nodes as f64
        );
    }
    println!("random states, {secs} s: lower bounds {bounds:?}");
}
