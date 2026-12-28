//! What each choice of tables costs: time to prove each length on a random state, and
//! the fast solver's nodes per second.
//! `cargo run --release -p hypersolve --example bench_tables`

use std::time::Duration;

use hypersolve::{
    DistanceTable, FastConfig, FastOptions, FastSolver, FastTables, OptimalConfig, OptimalOptions,
    OptimalSolver, OptimalTables, scramble,
};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

fn main() {
    let store = TableStore::default();
    let state = scramble::target(b"bench tables");
    let [small, medium, large] = DistanceTable::ALL;
    for (table, resident) in [
        (large, true),
        (large, false),
        (medium, true),
        (small, true),
        (small, false),
    ] {
        let config = OptimalConfig {
            table,
            frontier: false,
            resident,
        };
        let tables = OptimalTables::load_with(&store, BuildOptions::default(), config).unwrap();
        let mb = tables.bytes() as f64 / 1e6;
        let solver = OptimalSolver::new(tables);
        print!("{table:?}, resident {resident:5}: {mb:4.0} MB;");
        for max_length in [10, 11] {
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
        let tables = FastTables::load_with(
            &store,
            BuildOptions::default(),
            FastConfig {
                resident,
                ..FastConfig::default()
            },
        )
        .unwrap();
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
