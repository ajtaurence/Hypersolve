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

#[test]
#[ignore = "loads or builds ~360 MB of tables; run with --release -- --ignored"]
fn max_length_caps_solutions_from_the_start() {
    let solver =
        FastSolver::new(FastTables::load(&TableStore::default(), BuildOptions::default()).unwrap());
    let mut rng = rand::rngs::StdRng::seed_from_u64(2);
    for _ in 0..5 {
        let c = Cube::random(&mut rng);
        let mut reported = Vec::new();
        let r = solver.solve_with(
            &c,
            &FastOptions {
                time_limit: Some(Duration::from_millis(500)),
                max_length: Some(21),
                ..FastOptions::default()
            },
            &mut |s| reported.push(s.len()),
        );
        // Every solution reported beats the cap, and each beats the last.
        assert!(reported.iter().all(|&l| l <= 21), "{reported:?}");
        assert!(reported.windows(2).all(|w| w[1] < w[0]));
        let s = r.solution.expect("a solution of at most 21 moves");
        assert!(s.len() <= 21);
        assert!(c.apply_all(s.iter().copied()).is_solved());
    }
    // No random state is 5 moves from solved: nothing is found, and the search ends
    // at once rather than at the time limit.
    let c = Cube::random(&mut rng);
    let r = solver.solve(
        &c,
        &FastOptions {
            time_limit: Some(Duration::from_secs(5)),
            max_length: Some(5),
            ..FastOptions::default()
        },
    );
    assert_eq!(r.solution, None);
    assert!(r.exhausted);
    assert!(r.elapsed < Duration::from_secs(1));
}
