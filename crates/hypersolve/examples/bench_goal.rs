//! How far searches for partial goals reach.
//!
//! `cargo run --release -p hypersolve --example bench_goal -- [states] [seconds] [goal] [open]`
//!
//! Runs both searches of the goal solver on random states for a few goals (or those whose
//! name contains `goal`), each for the time given. With `open`, from any state whose stickers
//! of the goal's colors, or on its pieces, are where the random state has them, but for one of
//! them. (With all of them it is the same as from the state.)

use std::time::{Duration, Instant};

use hypersolve::goal::GoalSolver;
use hypersolve::{BuildOptions, FastOptions, FastSolver, FastTables, OptimalOptions, TableStore};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{place, sticker_side};
use hypersolve_core::{Cube, Face, Goal};
use rand::SeedableRng;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let states: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(2);
    let secs: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let only = args.get(3).cloned().unwrap_or_default();
    let open = args.get(4).is_some_and(|s| s == "open");
    let limit = Duration::from_secs_f64(secs);
    let solved = Oracle::SOLVED.stickers();
    let colors = |faces: &[Face]| {
        Goal::painted(&std::array::from_fn(|i| {
            faces.contains(&sticker_side(i)).then_some(solved[i])
        }))
    };
    // Each piece's O or I sticker on the O or I cell, whichever it is.
    let either = (1 << Face::O as u8) | (1 << Face::I as u8);
    let axis = Goal::new(std::array::from_fn(|i| {
        if i % 4 == 3 { either } else { u8::MAX }
    }));
    let mut goals: Vec<(String, Goal)> = vec![
        ("O color".into(), colors(&[Face::O])),
        ("O and I colors".into(), colors(&[Face::O, Face::I])),
        ("O and U colors".into(), colors(&[Face::O, Face::U])),
        ("ORU colors".into(), colors(&[Face::O, Face::R, Face::U])),
        ("O or I".into(), axis),
    ];
    for n in [2, 4, 6, 8, 9, 10, 12, 14, 16] {
        // Position 15 down to 0: the O cell first.
        let painted = std::array::from_fn(|i| (15 - i / 4 < n).then_some(solved[i]));
        goals.push((format!("{n:2} pieces"), Goal::painted(&painted)));
    }
    let threads = OptimalOptions::default().threads;
    let store = TableStore::default();
    let fast = FastSolver::new(FastTables::load(&store, BuildOptions::default()));
    for (name, goal) in goals.iter().filter(|(n, _)| n.contains(&only)) {
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        for _ in 0..states {
            let c = Cube::random(&mut rng);
            let start = Instant::now();
            let solver = if open {
                let state = Oracle::from_cube(&c);
                let shown = state.stickers();
                let mut painting = [None; 64];
                let mut left_out = false;
                for (i, color) in solved.iter().enumerate() {
                    let about = if name.ends_with("pieces") {
                        let n: usize = name.trim()[..2].trim().parse().expect("a number");
                        15 - i / 4 < n
                    } else {
                        name.contains(color.symbol())
                    };
                    let at = place(&state, i);
                    painting[at] = (about && left_out).then_some(shown[at]);
                    left_out |= about;
                }
                GoalSolver::between(&Goal::painted(&painting), goal, threads)
            } else {
                GoalSolver::new(&c, goal, threads)
            }
            .expect("possible");
            let setup = start.elapsed();
            let start = Instant::now();
            let mut quick = String::new();
            let options = FastOptions {
                threads,
                time_limit: Some(limit),
                ..FastOptions::default()
            };
            solver.improve(Some(&fast), &options, &mut |s| {
                quick += &format!("{} in {:.2}, ", s.len(), start.elapsed().as_secs_f64());
            });
            let r = solver.solve(&OptimalOptions {
                time_limit: Some(limit),
                ..OptimalOptions::default()
            });
            println!(
                "{name:14} | setup {:.2} | {} {:2} in {:.2} s, {:6.1} M nodes | {quick}",
                setup.as_secs_f64(),
                if r.finished { "   exact" } else { "at least" },
                r.lower_bound,
                r.elapsed.as_secs_f64(),
                r.nodes as f64 / 1e6,
            );
        }
    }
}
