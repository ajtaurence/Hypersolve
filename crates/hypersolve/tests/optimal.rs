//! Optimal solver against brute force (needs about 1.3 GB of tables, built on first
//! use into the default table directory).

use std::collections::HashSet;
use std::time::Duration;

use hypersolve::{OptimalOptions, OptimalSolver, OptimalTables};
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Move};
use hypersolve_tables::ball::ExactBall;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::{Rng, SeedableRng};

fn solver() -> OptimalSolver {
    OptimalSolver::new(
        OptimalTables::load(&TableStore::default(), BuildOptions::default()).unwrap(),
    )
}

fn face(m: Move) -> usize {
    m.index() / 23
}

/// Calls `f` with every move sequence of length `n` from `c` (no two consecutive moves
/// on one cell) and the state it reaches.
fn sequences(c: &Cube, n: usize, path: &mut Vec<Move>, f: &mut dyn FnMut(&[Move], &Cube)) {
    if n == 0 {
        f(path, c);
        return;
    }
    let last = path.last().map_or(usize::MAX, |&m| face(m));
    for m in Move::all().filter(|&m| face(m) != last) {
        path.push(m);
        sequences(&c.apply(m), n - 1, path, f);
        path.pop();
    }
}

/// Distance by meet in the middle with no heuristic: the shortest `k + ball(x)` over
/// sequences of `k` moves to `x`, with the exact (not symmetry-reduced) ball of
/// radius 4, so it shares nothing with the solver's class ball.
fn brute_distance(ball: &ExactBall, c: &Cube, max_k: usize) -> usize {
    let mut best = usize::MAX;
    for k in 0..=max_k {
        sequences(c, k, &mut Vec::new(), &mut |_, x| {
            if let Some(d) = ball.get(x) {
                best = best.min(k + usize::from(d));
            }
        });
        if best <= k + usize::from(ball.radius()) {
            break;
        }
    }
    best
}

fn scramble(rng: &mut impl Rng, n: usize) -> Cube {
    let all: Vec<Move> = Move::all().collect();
    let mut c = Cube::SOLVED;
    for _ in 0..n {
        c = c.apply(all[rng.random_range(0..all.len())]);
    }
    c
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn optimal_lengths_match_brute_force() {
    let s = solver();
    let all: Vec<Move> = Move::all().collect();
    let exact = TableStore::default()
        .exact_ball("stm", &all, 4, BuildOptions::default())
        .unwrap();
    let options = OptimalOptions::default();
    let r = s.solve(&Cube::SOLVED, &options);
    assert_eq!(r.solutions, vec![Vec::<Move>::new()]);

    let mut rng = rand::rngs::StdRng::seed_from_u64(6);
    for n in 1..=8 {
        for _ in 0..4 {
            let c = scramble(&mut rng, n);
            let r = s.solve(&c, &options);
            let sol = &r.solutions[0];
            assert!(c.apply_all(sol.iter().copied()).is_solved());
            assert!(r.finished);
            assert_eq!(r.lower_bound, sol.len());
            assert_eq!(
                sol.len(),
                brute_distance(&exact, &c, 4),
                "scramble length {n}"
            );
        }
    }
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn n_shortest_lists_every_allowed_sequence() {
    let s = solver();
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    for n in [2, 3] {
        let c = scramble(&mut rng, n);
        let d = s.solve(&c, &OptimalOptions::default()).solutions[0].len();
        // All sequences of length d and d + 1 that solve c, by brute force, that the
        // sequence filter allows (the rest equal one of these up to short relations).
        let filter = SequenceFilter::new(&Move::all().collect::<Vec<_>>());
        let mut expected = HashSet::new();
        let mut all_solutions = 0;
        for len in [d, d + 1] {
            sequences(&c, len, &mut Vec::new(), &mut |p, x| {
                if x.is_solved() {
                    all_solutions += 1;
                    let ix: Vec<usize> = p.iter().map(|m| m.index()).collect();
                    if filter.allows(&ix) {
                        expected.insert(p.to_vec());
                    }
                }
            });
        }
        assert!(expected.len() <= all_solutions);
        let r = s.solve(
            &c,
            &OptimalOptions {
                max_solutions: usize::MAX,
                max_length: Some(d + 1),
                ..OptimalOptions::default()
            },
        );
        assert!(r.finished);
        let found: HashSet<Vec<Move>> = r.solutions.iter().cloned().collect();
        assert_eq!(found.len(), r.solutions.len(), "solutions are distinct");
        assert_eq!(found, expected);
        // In order of length.
        assert!(r.solutions.windows(2).all(|w| w[0].len() <= w[1].len()));
        // Asking for fewer returns a prefix of the same lengths.
        let r3 = s.solve(
            &c,
            &OptimalOptions {
                max_solutions: 3,
                ..OptimalOptions::default()
            },
        );
        // The search continues past d + 1 if needed, so there are always 3; those of
        // length at most d + 1 are among the brute-force ones.
        assert_eq!(r3.solutions.len(), 3);
        assert_eq!(r3.solutions[0].len(), d);
        for sol in r3.solutions.iter().filter(|s| s.len() <= d + 1) {
            assert!(expected.contains(sol));
        }
        assert!(r3.solutions.windows(2).all(|w| w[0].len() <= w[1].len()));
    }
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn timed_out_search_gives_a_sound_lower_bound() {
    let s = solver();
    let mut rng = rand::rngs::StdRng::seed_from_u64(8);
    let c = Cube::random(&mut rng);
    let r = s.solve(
        &c,
        &OptimalOptions {
            time_limit: Some(Duration::from_millis(300)),
            ..OptimalOptions::default()
        },
    );
    assert!(!r.finished);
    assert!(r.solutions.is_empty());
    // Random states are far beyond what 0.3 s can reach; the bound is still proven.
    assert!((7..=12).contains(&r.lower_bound), "{}", r.lower_bound);
    // A state at distance 6: a length limit of 5 proves the distance exceeds 5.
    let c = scramble(&mut rng, 6);
    let d = s.solve(&c, &OptimalOptions::default()).solutions[0].len();
    let r = s.solve(
        &c,
        &OptimalOptions {
            max_length: Some(d - 1),
            ..OptimalOptions::default()
        },
    );
    assert!(r.finished && r.solutions.is_empty());
    assert_eq!(r.lower_bound, d);
}

/// Listing thousands of solutions close to solved stops on time too.
#[test]
#[ignore = "loads 0.8 GB of solver tables"]
fn time_limit_holds_near_solved() {
    let tables = OptimalTables::load(&TableStore::default(), BuildOptions::default()).unwrap();
    let options = OptimalOptions {
        max_solutions: 10_000_000,
        time_limit: Some(std::time::Duration::from_millis(300)),
        ..OptimalOptions::default()
    };
    let c = scramble(&mut rand::rngs::StdRng::seed_from_u64(5), 4);
    let r = OptimalSolver::new(tables).solve(&c, &options);
    assert!(!r.finished && !r.solutions.is_empty());
    assert!(r.elapsed.as_millis() < 600, "{:?}", r.elapsed);
}

/// Smaller balls, and tables mapped from disk, change the speed but not the answers.
#[test]
#[ignore = "loads 0.8 GB of solver tables"]
fn table_choices_agree() {
    use hypersolve::{DistanceTable, OptimalConfig};
    let store = TableStore::default();
    let load = |table, resident| {
        let config = OptimalConfig { table, resident };
        OptimalSolver::new(
            OptimalTables::load_with(&store, BuildOptions::default(), config).unwrap(),
        )
    };
    let solvers = [
        load(DistanceTable::Large, true),
        load(DistanceTable::Medium, true),
        load(DistanceTable::Small, true),
        load(DistanceTable::Small, false),
    ];
    let mut rng = rand::rngs::StdRng::seed_from_u64(77);
    let options = OptimalOptions {
        max_solutions: 5,
        ..OptimalOptions::default()
    };
    for n in 0..9 {
        let c = scramble(&mut rng, n);
        let lengths: Vec<Vec<usize>> = solvers
            .iter()
            .map(|s| {
                s.solve(&c, &options)
                    .solutions
                    .iter()
                    .map(Vec::len)
                    .collect()
            })
            .collect();
        assert!(lengths.iter().all(|l| *l == lengths[0]), "{n}: {lengths:?}");
    }
}

/// Two tables of different radius find the same solutions farther from solved.
#[test]
#[ignore = "loads 1.1 GB of solver tables"]
fn deep_solutions_agree() {
    use hypersolve::{DistanceTable, OptimalConfig};
    let store = TableStore::default();
    let [small, large] = [DistanceTable::Small, DistanceTable::Large].map(|table| {
        let config = OptimalConfig {
            table,
            ..OptimalConfig::default()
        };
        OptimalSolver::new(
            OptimalTables::load_with(&store, BuildOptions::default(), config).unwrap(),
        )
    });
    let mut rng = rand::rngs::StdRng::seed_from_u64(12);
    let mut deep = 0;
    for n in [10, 10, 11, 11, 11, 11, 11, 12, 12, 12] {
        let c = scramble(&mut rng, n);
        let d = large.solve(&c, &OptimalOptions::default()).lower_bound;
        assert!(d <= n);
        if d > 10 {
            // Too slow with the small table.
            continue;
        }
        // Every solution of the shortest length.
        let options = OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(d),
            ..OptimalOptions::default()
        };
        let [a, b] = [&small, &large].map(|s| {
            let mut found = s.solve(&c, &options).solutions;
            found.sort_unstable_by_key(|s| s.iter().map(|m| m.index()).collect::<Vec<_>>());
            found
        });
        assert!(
            !a.is_empty() && a == b,
            "distance {d}: {} and {}",
            a.len(),
            b.len()
        );
        deep += u32::from(d >= 9);
    }
    assert!(deep >= 4, "only {deep}");
}
