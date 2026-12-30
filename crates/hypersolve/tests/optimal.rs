//! Optimal solver against brute force. Most need about 1.3 GB of tables, built on first use
//! into the default table directory; the others build small ones of their own.

use std::collections::HashSet;
use std::time::Duration;

use hypersolve::{OptimalOptions, OptimalSolver, OptimalTables};
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Move};
use hypersolve_tables::ball::ExactBall;
use hypersolve_tables::cell_filter::CellFilter;
use hypersolve_tables::class_ball::ClassBall;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::{Rng, SeedableRng};

fn solver() -> OptimalSolver {
    OptimalSolver::new(OptimalTables::load(
        &TableStore::default(),
        BuildOptions::default(),
    ))
}

/// A solver that looks up only states within 2 moves of solved, so that a search of length 6
/// goes through every stage.
fn small_solver() -> OptimalSolver {
    let threads = BuildOptions::default().threads;
    OptimalSolver::new(OptimalTables {
        ball: ClassBall::build(1, threads),
        cells: CellFilter::build(2, 1 << 20, threads),
    })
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
fn small_tables_give_optimal_lengths() {
    let s = small_solver();
    let all: Vec<Move> = Move::all().collect();
    let ball = ExactBall::build(&all, 3);
    let mut rng = rand::rngs::StdRng::seed_from_u64(5);
    let mut seen = [0; 7];
    for i in 0..60 {
        let c = scramble(&mut rng, i % 7);
        let r = s.solve(&c, &OptimalOptions::default());
        assert!(r.finished);
        let path = &r.solutions[0];
        assert!(c.apply_all(path.iter().copied()).is_solved());
        assert_eq!(path.len(), r.lower_bound);
        // Checked without the solver, by meeting in the middle.
        assert_eq!(path.len(), meet(&ball, &c).unwrap(), "{c}");
        seen[path.len()] += 1;
    }
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
}

/// A panic in one thread ends the search, though the others have no limit.
#[test]
fn a_panic_stops_every_thread() {
    let s = small_solver();
    let options = OptimalOptions {
        threads: 4,
        max_solutions: usize::MAX,
        ..OptimalOptions::default()
    };
    let c = scramble(&mut rand::rngs::StdRng::seed_from_u64(1), 5);
    let search = || s.solve_with(&c, &options, &mut |_| panic!("on purpose"));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(search)).is_err());
}

/// The distance, if at most 6: the least sum over a ball of radius 3 around each end.
fn meet(ball: &ExactBall, c: &Cube) -> Option<usize> {
    if let Some(d) = ball.get(c) {
        return Some(d.into());
    }
    let mut layer = vec![*c];
    for k in 1..=3 {
        let mut next = HashSet::new();
        for x in &layer {
            next.extend(Move::all().map(|m| x.apply(m)));
        }
        if next.iter().any(|x| ball.get(x) == Some(3)) {
            return Some(k + 3);
        }
        layer = next.into_iter().collect();
    }
    None
}

#[test]
fn small_tables_find_every_allowed_sequence() {
    let s = small_solver();
    let all: Vec<Move> = Move::all().collect();
    let filter = SequenceFilter::new(&all);
    let ball = ExactBall::build(&all, 3);
    let mut long = 0;
    for near in [&[][..], &[70], &[7, 30], &[7, 30, 80]] {
        let c = Cube::SOLVED.apply_all(near.iter().map(|&i| all[i]));
        let mut expected = HashSet::new();
        for n in 0..=6 {
            list(&filter, &ball, &c, n, &mut Vec::new(), &mut expected);
        }
        long += expected.iter().filter(|s| s.len() == 6).count();
        let options = OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(6),
            // More than an Instant can hold.
            time_limit: Some(Duration::MAX),
            ..OptimalOptions::default()
        };
        let r = s.solve(&c, &options);
        assert!(r.finished);
        let got: HashSet<Vec<Move>> = r.solutions.iter().cloned().collect();
        assert_eq!(got.len(), r.solutions.len());
        assert_eq!(got, expected);
    }
    assert!(long > 10, "{long} of length 6");

    // A sequence for each pair of cells twisted in the third and fourth moves of six: those
    // are generated together and looked up by cell.
    let mut rng = rand::rngs::StdRng::seed_from_u64(6);
    for (a, b) in (0..16).map(|i| (i / 4, i % 4)).filter(|(a, b)| a != b) {
        let path = loop {
            let path: [Move; 6] = std::array::from_fn(|_| all[rng.random_range(0..92)]);
            if (path[2].axis(), path[3].axis()) == (a, b) && allowed(&filter, &path) {
                break path;
            }
        };
        let c = Cube::SOLVED.apply_all(path).inverse();
        let options = OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(6),
            ..OptimalOptions::default()
        };
        let r = s.solve(&c, &options);
        assert!(r.solutions.iter().any(|s| s[..] == path), "{a} then {b}");
    }
}

/// Whether a sequence passes the filter, move by move.
fn allowed(filter: &SequenceFilter, path: &[Move]) -> bool {
    let at = |i: Option<usize>| i.map_or(filter.none(), |i| path[i].index());
    (0..path.len()).all(|i| {
        let after = filter.after(at(i.checked_sub(2)), at(i.checked_sub(1)));
        after >> path[i].index() & 1 == 1
    })
}

/// Every sequence of `n` moves that solves `c` and passes the filter, going through all of
/// them but those that are too far from solved with 3 moves left.
fn list(
    filter: &SequenceFilter,
    ball: &ExactBall,
    c: &Cube,
    n: usize,
    path: &mut Vec<Move>,
    out: &mut HashSet<Vec<Move>>,
) {
    if n <= 3 && ball.get(c).is_none_or(|d| usize::from(d) > n) {
        return;
    }
    if n == 0 {
        out.insert(path.clone());
        return;
    }
    for m in Move::all() {
        path.push(m);
        if allowed(filter, &path[path.len().saturating_sub(3)..]) {
            list(filter, ball, &c.apply(m), n - 1, path, out);
        }
        path.pop();
    }
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn optimal_lengths_match_brute_force() {
    let s = solver();
    let all: Vec<Move> = Move::all().collect();
    let exact = TableStore::default().exact_ball("stm", &all, 4, BuildOptions::default());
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
    let tables = OptimalTables::load(&TableStore::default(), BuildOptions::default());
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
        OptimalSolver::new(OptimalTables::load_with(
            &store,
            BuildOptions::default(),
            config,
        ))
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
        OptimalSolver::new(OptimalTables::load_with(
            &store,
            BuildOptions::default(),
            config,
        ))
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
