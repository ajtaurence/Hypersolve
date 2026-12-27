//! What each choice of tables costs: time to prove each length on a random state, and
//! the fast solver's nodes per second.
//! `cargo run --release -p hypersolve --example bench_tables`

use std::time::Duration;

use hypersolve::{
    FastOptions, FastSolver, FastTables, OptimalConfig, OptimalOptions, OptimalSolver,
    OptimalTables, scramble,
};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

fn main() {
    let store = TableStore::default();
    let state = scramble::target(b"bench tables");
    for (ball_radius, resident) in [(6, true), (6, false), (5, true), (5, false), (4, true)] {
        let config = OptimalConfig {
            ball_radius,
            resident,
        };
        let tables = OptimalTables::load_with(&store, BuildOptions::default(), config).unwrap();
        let mb = tables.bytes() as f64 / 1e6;
        let solver = OptimalSolver::new(tables);
        print!("ball {ball_radius}, resident {resident:5}: {mb:4.0} MB;");
        for max_length in [9, 10] {
            let options = OptimalOptions {
                max_length: Some(max_length),
                time_limit: Some(Duration::from_secs(12)),
                ..OptimalOptions::default()
            };
            let r = solver.solve(&state, &options);
            print!("  >{max_length} in {:.2?} ({})", r.elapsed, r.finished);
        }
        println!();
    }
    for resident in [true, false] {
        let tables = FastTables::load_with(&store, BuildOptions::default(), resident).unwrap();
        let solver = FastSolver::new(tables);
        let options = FastOptions {
            time_limit: Some(Duration::from_secs(3)),
            ..FastOptions::default()
        };
        let r = solver.solve(&state, &options);
        println!(
            "fast, resident {resident:5}: {:.0} M nodes/s, {} moves",
            r.nodes as f64 / r.elapsed.as_secs_f64() / 1e6,
            r.solution.map_or(0, |s| s.len())
        );
    }
}
