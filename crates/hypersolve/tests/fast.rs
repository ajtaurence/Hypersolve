//! End-to-end fast solver test (needs the ~360 MB of solver tables, built on first use
//! into the default table directory).

use std::time::Duration;

use hypersolve::{FastOptions, FastSolver, FastTables};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::SeedableRng;

#[test]
#[ignore = "loads or builds ~360 MB of tables; run with --release -- --ignored"]
fn solves_random_and_short_states() {
    let solver =
        FastSolver::new(FastTables::load(&TableStore::default(), BuildOptions::default()).unwrap());
    let options = FastOptions {
        time_limit: Some(Duration::from_millis(300)),
        ..FastOptions::default()
    };
    assert_eq!(solver.solve(&Cube::SOLVED, &options).solution, Some(vec![]));

    let mut rng = rand::rngs::StdRng::seed_from_u64(1);
    for _ in 0..10 {
        let c = Cube::random(&mut rng);
        let s = solver.solve(&c, &options).solution.unwrap();
        assert!(c.apply_all(s.iter().copied()).is_solved());
        assert!(s.len() <= 26, "{} moves", s.len());
    }
    // Short scrambles: the solver should find something no longer than the scramble.
    for n in 1..=6 {
        let scramble: Vec<Move> = (0..n)
            .map(|i| Move::all().nth((i * 41 + 3) % 92).unwrap())
            .collect();
        let c = Cube::SOLVED.apply_all(scramble.iter().copied());
        let r = solver.solve(
            &c,
            &FastOptions {
                target_length: Some(n),
                ..options.clone()
            },
        );
        let s = r.solution.unwrap();
        assert!(c.apply_all(s.iter().copied()).is_solved());
        assert!(s.len() <= n, "scramble of {n} solved in {}", s.len());
    }
}
