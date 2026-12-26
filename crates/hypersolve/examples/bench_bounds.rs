//! Bounds benchmark: how the thread split between the fast solver and the optimal
//! search affects the bounds.
//!
//! `cargo run --release -p hypersolve --example bench_bounds -- [seconds] [states]`
//!
//! For scrambles of 11–12 moves (often within reach of meeting) and random states,
//! prints the bounds reached with the default (both sides on every thread) and
//! with fixed splits.

use std::time::Duration;

use hypersolve::{BoundsOptions, BoundsSolver};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::{Rng, SeedableRng};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let per: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3);
    let solver = BoundsSolver::load(&TableStore::default(), BuildOptions::default()).unwrap();
    let all: Vec<Move> = Move::all().collect();
    let mut rng = rand::rngs::StdRng::seed_from_u64(0xb0);
    let mut states = Vec::new();
    for n in [11, 12] {
        for _ in 0..per {
            let c = (0..n).fold(Cube::SOLVED, |c, _| c.apply(all[rng.random_range(0..92)]));
            states.push((format!("scramble {n}"), c));
        }
    }
    for _ in 0..per {
        states.push(("random".to_owned(), Cube::random(&mut rng)));
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for (label, c) in &states {
        let mut row = format!("{label:12}");
        for (name, fast, optimal) in [
            ("shared", threads, threads),
            ("split", threads / 2, threads / 2),
            ("fast 1/4", threads / 4, 3 * threads / 4),
        ] {
            let r = solver.solve(
                c,
                &BoundsOptions {
                    fast_threads: fast,
                    optimal_threads: optimal,
                    time_limit: Some(Duration::from_secs_f64(secs)),
                    stop: None,
                },
            );
            let upper = r.upper().map_or("-".to_owned(), |u| u.to_string());
            let when = if r.is_optimal() {
                format!("met in {:.1} s", r.elapsed.as_secs_f64())
            } else {
                String::new()
            };
            row += &format!(" | {name:8}: {:2}..{upper:2} {when:15}", r.lower);
        }
        println!("{row}");
    }
}
