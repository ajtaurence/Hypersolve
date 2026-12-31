//! How well searches do for patterns that come up in practice, such as last layer algorithms.
//!
//! `cargo run --release -p hypersolve --example bench_patterns -- [cases] [seconds] [pattern]`
//!
//! For a few random cases of each pattern (or those whose name contains `pattern`), runs both
//! searches of the goal solver, each for the time given, and the fast solver on one way to
//! fill in the pattern, as if nothing were open.

use std::sync::Arc;
use std::time::{Duration, Instant};

use hypersolve::goal::GoalSolver;
use hypersolve::{
    BuildOptions, FastOptions, FastSolver, FastTables, OptimalOptions, OptimalSolver,
    OptimalTables, TableStore,
};
use hypersolve_core::geometry::position_vector;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{Painting, sticker_side};
use hypersolve_core::{Cube, Face, Goal};
use rand::SeedableRng;
use rand::rngs::StdRng;

/// What is painted of a case whose pieces of the I layer are solved: all of those, and of the
/// others what `keep` says about a sticker's index and color.
fn pattern(case: &Oracle, keep: impl Fn(usize, Face) -> bool) -> Painting {
    let colors = case.stickers();
    std::array::from_fn(|i| {
        let below = position_vector((i / 4) as u8)[3] < 0;
        (below || keep(i, colors[i])).then_some(colors[i])
    })
}

/// A random state that looks like `painting`.
fn like(painting: &Painting, rng: &mut StdRng) -> Oracle {
    let state = Goal::painted(painting).random_state(rng);
    state.expect("the pattern has states")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cases: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(3);
    let secs: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let only = args.get(3).cloned().unwrap_or_default();
    let limit = Duration::from_secs_f64(secs);
    let threads = OptimalOptions::default().threads;
    let solved = Oracle::SOLVED;
    let layer = pattern(&solved, |_, _| false);
    let oriented = pattern(&solved, |_, c| c == Face::O);
    // The position of a sticker of the last layer among its eight.
    let nth = |i: usize| {
        let v = position_vector((i / 4) as u8);
        (0..3).fold(0, |n, a| n | usize::from(v[a] > 0) << a)
    };

    type Make<'a> = Box<dyn Fn(&mut StdRng) -> (Painting, Painting) + 'a>;
    let full = solved.stickers().map(Some);
    let patterns: Vec<(&str, Make<'_>)> = vec![
        // Any last layer with the O stickers where the case has them.
        (
            "OLL",
            Box::new(|rng| {
                let case = like(&layer, rng);
                (pattern(&case, |_, c| c == Face::O), full)
            }),
        ),
        // The same, but it only has to be oriented in the end.
        (
            "orient only",
            Box::new(|rng| {
                let case = like(&layer, rng);
                (pattern(&case, |_, c| c == Face::O), oriented)
            }),
        ),
        // An oriented last layer that stays so, and of which half has to be right in the end.
        (
            "place four",
            Box::new(|rng| {
                let case = like(&oriented, rng);
                let to = pattern(&solved, |i, c| c == Face::O || nth(i) < 4);
                (case.stickers().map(Some), to)
            }),
        ),
        // Four of an oriented last layer are where the case has them, and the rest anywhere.
        (
            "PLL of four",
            Box::new(|rng| {
                let case = like(&oriented, rng);
                (pattern(&case, |i, c| c == Face::O || nth(i) < 4), full)
            }),
        ),
        // The same with five.
        (
            "PLL of five",
            Box::new(|rng| {
                let case = like(&oriented, rng);
                (pattern(&case, |i, c| c == Face::O || nth(i) < 5), full)
            }),
        ),
        // Six are known, and all the last two can differ by is how they are turned.
        (
            "PLL of six",
            Box::new(|rng| {
                let case = like(&oriented, rng);
                (pattern(&case, |i, c| c == Face::O || nth(i) < 6), full)
            }),
        ),
        // One layer from any state.
        (
            "first layer",
            Box::new(|rng| {
                let case = Oracle::from_cube(&Cube::random(rng));
                (case.stickers().map(Some), layer)
            }),
        ),
    ];
    assert_eq!(sticker_side(63), Face::O);

    let store = TableStore::default();
    let fast = FastSolver::new(FastTables::load(&store, BuildOptions::default()));
    let tables = OptimalTables::load(&store, BuildOptions::default());
    let optimal = Arc::new(OptimalSolver::new(tables));
    for (name, make) in patterns.iter().filter(|(n, _)| n.contains(&only)) {
        let mut rng = StdRng::seed_from_u64(3);
        let mut sums = [(0, 0); 2];
        for _ in 0..cases {
            let (from, to) = make(&mut rng);
            // The search goes from a whole painting, whichever end that is.
            let whole = |p: &Painting| p.iter().all(Option::is_some);
            let (a, b) = (like(&from, &mut rng), like(&to, &mut rng));
            let start = Instant::now();
            let solver = if whole(&from) {
                GoalSolver::new(&a.to_cube(), &Goal::painted(&to), threads)
            } else if whole(&to) {
                GoalSolver::new(&b.to_cube(), &Goal::painted(&from), threads)
            } else {
                GoalSolver::between(&Goal::painted(&from), &Goal::painted(&to), threads)
            }
            .expect("possible");
            let setup = start.elapsed();
            let start = Instant::now();
            let (mut quick, mut best) = (String::new(), None);
            solver.improve(Some(&fast), threads, None, Some(limit), None, &mut |s| {
                quick += &format!("{} in {:.1}, ", s.len(), start.elapsed().as_secs_f64());
                best = Some(s.len());
            });
            let options = OptimalOptions {
                time_limit: Some(limit),
                ..OptimalOptions::default()
            };
            let optimal = || Some(optimal.clone());
            let proven =
                solver.solve_with_progress(&options, Some(&optimal), &mut |_| {}, &mut |_| {});
            let options = FastOptions {
                time_limit: Some(limit),
                ..FastOptions::default()
            };
            let rest = b.to_cube().inverse().then(&a.to_cube());
            let one = fast.solve(&rest, &options).solution.map(|s| s.len());
            for (sum, found) in sums.iter_mut().zip([best, one]) {
                if let Some(n) = found {
                    *sum = (sum.0 + n, sum.1 + 1);
                }
            }
            let one = one.map_or("none".to_owned(), |n| n.to_string());
            println!(
                "{name:12} | setup {:.1} | {} {:2} in {:.1} | one case {one} | {quick}",
                setup.as_secs_f64(),
                if proven.finished { "exact" } else { "at least" },
                proven.lower_bound,
                proven.elapsed.as_secs_f64(),
            );
        }
        // Of those found.
        let mean = sums.map(|(sum, n)| match n {
            0 => "none found".to_owned(),
            _ => format!("{:.1} ({n} found)", sum as f64 / n as f64),
        });
        println!("{name:12} | mean {}, one case {}", mean[0], mean[1]);
    }
}
