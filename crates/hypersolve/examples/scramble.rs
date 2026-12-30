//! Prints a random-state scramble: `scramble [SEED_HEX]` (a fresh seed if omitted),
//! as `seed index moves`, the line format of `tests/fixtures/scrambles.txt`.

use std::time::Duration;

use hypersolve::scramble::{self, Seed};
use hypersolve::{FastOptions, FastSolver, FastTables};
use hypersolve_core::Notation;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

fn main() {
    let solver = FastSolver::new(FastTables::load(
        &TableStore::default(),
        BuildOptions::default(),
    ));
    let options = FastOptions {
        time_limit: Some(Duration::from_millis(500)),
        ..FastOptions::default()
    };
    let seeds: Vec<Seed> = std::env::args()
        .skip(1)
        .map(|s| s.parse().expect("seed must be hex"))
        .collect();
    let scrambles: Vec<_> = if seeds.is_empty() {
        vec![scramble::random(&solver, &mut rand::rng(), &options).unwrap()]
    } else {
        seeds
            .into_iter()
            .map(|s| scramble::from_seed(&solver, s, &options).unwrap())
            .collect()
    };
    for s in scrambles {
        let twists: Vec<_> = s.moves.iter().map(|m| m.twist()).collect();
        println!(
            "{} {} {}",
            s.seed,
            scramble::target(&s.seed.0).index(),
            Notation::Standard.format_sequence(&twists)
        );
    }
}
