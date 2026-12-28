//! Compares the optimal search with and without a frontier on disk.
//!
//! `cargo run --release -p hypersolve --example bench_frontier -- RADIUS FILE BUILD_MB SEARCH_MB DEPTH [plain]`
//!
//! Builds the frontier in FILE if it isn't there, then rules out lengths up to DEPTH
//! on a random state, with the frontier (and first without it, given `plain`).

use std::path::Path;
use std::time::Instant;

use hypersolve::{OptimalConfig, OptimalOptions, OptimalSolver, OptimalTables, scramble};
use hypersolve_tables::frontier::Frontier;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let number = |i: usize| args[i].parse::<usize>().expect("a number");
    let (radius, path) = (number(1) as u8, Path::new(&args[2]));
    if !path.exists() {
        let t = Instant::now();
        let last = std::sync::atomic::AtomicU32::new(0);
        let progress = |f: f64| {
            let percent = (f * 100.0) as u32;
            if last.fetch_max(percent, std::sync::atomic::Ordering::Relaxed) < percent {
                eprintln!("{percent}% at {:.0?}", t.elapsed());
            }
            true
        };
        let f = Frontier::build(path, radius, number(3) << 20, &progress).unwrap();
        println!("built {} classes in {:.1?}", f.len(), t.elapsed());
    }
    let depth = number(5);
    if depth == 0 {
        return;
    }
    let f = Frontier::load(path, false).unwrap();
    println!(
        "radius {}: {} classes, {:.2} GB",
        f.radius(),
        f.len(),
        f.bytes() as f64 / 1e9
    );
    let config = OptimalConfig::default();
    let mut tables =
        OptimalTables::load_with(&TableStore::default(), BuildOptions::default(), config).unwrap();
    let state = scramble::target(b"bench tables");
    let run = |solver: &OptimalSolver| {
        let options = OptimalOptions {
            max_length: Some(depth),
            frontier_memory: number(4) << 20,
            ..OptimalOptions::default()
        };
        let mut at = Instant::now();
        let start = at;
        let r = solver.solve_with_progress(&state, &options, &mut |_| {}, &mut |d| {
            println!(
                "  proved {d} after {:.2?} (+{:.2?})",
                start.elapsed(),
                at.elapsed()
            );
            at = Instant::now();
        });
        println!(
            "  proved {} after {:.2?} (+{:.2?})",
            r.lower_bound,
            start.elapsed(),
            at.elapsed()
        );
    };
    if args.get(6).is_some() {
        println!("without:");
        let solver = OptimalSolver::new(tables);
        run(&solver);
        drop(solver);
        tables = OptimalTables::load_with(&TableStore::default(), BuildOptions::default(), config)
            .unwrap();
    }
    tables.frontier = Some(f);
    println!("with:");
    run(&OptimalSolver::new(tables));
}
