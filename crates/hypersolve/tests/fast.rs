//! End-to-end fast solver test (needs the ~1.6 GB of solver tables, built on first use
//! into the default table directory).

use std::time::Duration;

use hypersolve::{FastConfig, FastOptions, FastSolver, FastTables};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::SeedableRng;

#[test]
#[ignore = "loads or builds ~1.6 GB of tables; run with --release -- --ignored"]
fn solves_random_and_short_states() {
    let solver = FastSolver::new(FastTables::load(
        &TableStore::default(),
        BuildOptions::default(),
    ));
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

/// The two-phase search does better than the three phases alone, and gives way to them
/// when it runs out of work.
#[test]
#[ignore = "loads or builds ~1.6 GB of tables; run with --release -- --ignored"]
fn two_phases_beat_three() {
    let load = |two_phase| {
        let config = FastConfig {
            two_phase,
            ..FastConfig::default()
        };
        let store = TableStore::default();
        FastSolver::new(FastTables::load_with(
            &store,
            BuildOptions::default(),
            config,
        ))
    };
    let options = FastOptions {
        time_limit: Some(Duration::from_secs(2)),
        ..FastOptions::default()
    };
    let mean = |solver: FastSolver| {
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        let mut total = 0;
        for _ in 0..8 {
            let c = Cube::random(&mut rng);
            let s = solver.solve(&c, &options).solution.unwrap();
            assert!(c.apply_all(s.iter().copied()).is_solved());
            total += s.len();
        }
        total
    };
    let (three, two) = (mean(load(false)), mean(load(true)));
    assert!(two < three, "{two} against {three}");

    // No random state is 9 moves from solved. Every round of the two-phase search is too
    // short to be worth it, so the three phases finish the job.
    let c = Cube::random(&mut rand::rngs::StdRng::seed_from_u64(4));
    let r = load(true).solve(
        &c,
        &FastOptions {
            time_limit: Some(Duration::from_secs(20)),
            max_length: Some(9),
            ..FastOptions::default()
        },
    );
    assert_eq!((r.solution, r.exhausted), (None, true));
}

#[test]
#[ignore = "loads or builds ~1.6 GB of tables; run with --release -- --ignored"]
fn max_length_caps_solutions_from_the_start() {
    let solver = FastSolver::new(FastTables::load(
        &TableStore::default(),
        BuildOptions::default(),
    ));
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
