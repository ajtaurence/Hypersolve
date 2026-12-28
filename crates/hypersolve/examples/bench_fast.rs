//! Fast-solver benchmark over a fixed set of random states.
//!
//! `cargo run --release -p hypersolve --example bench_fast -- [states] [seconds] [threads] [layout] [three]`
//!
//! `layout`: `N` searches N distinct images, partitioning each between
//! `threads / N` workers (default: one image per thread); `dupK` searches
//! `threads / K` images, each by K workers using *different frames of the same class*
//! (equivalent searches in different orders, unpartitioned). `three` leaves out the
//! two-phase search.

use std::time::Duration;

use hypersolve::fast::{Image, Task, distinct_images, image_class, plan};
use hypersolve::{FastConfig, FastOptions, FastSolver, FastTables};
use hypersolve_core::{Cube, Symmetry};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::SeedableRng;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(100);
    let secs: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let threads: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(8);
    let layout = args.get(4).cloned().unwrap_or_else(|| threads.to_string());
    let tasks: Vec<Task> = if let Some(k) = layout.strip_prefix("dup") {
        let k: usize = k.parse().expect("dupK");
        let images = distinct_images();
        (0..threads)
            .map(|t| {
                let base = images[t % (threads / k)];
                let copy = t / (threads / k);
                let class = image_class(base.symmetry);
                let symmetry = Symmetry::all()
                    .filter(|&s| image_class(s) == class)
                    .nth(copy * 5)
                    .unwrap();
                Task {
                    image: Image {
                        symmetry,
                        inverse: base.inverse,
                    },
                    part: 0,
                    parts: 1,
                }
            })
            .collect()
    } else {
        plan(threads, layout.parse().expect("number of images"))
    };

    let config = FastConfig {
        two_phase: args.get(5).is_none_or(|a| a != "three"),
        ..FastConfig::default()
    };
    let store = TableStore::default();
    let t0 = std::time::Instant::now();
    let tables = FastTables::load_with(&store, BuildOptions::default(), config).unwrap();
    eprintln!(
        "tables: {} MB from {} in {:.1?}",
        tables.bytes() >> 20,
        store.dir().display(),
        t0.elapsed()
    );
    let solver = FastSolver::new(tables);

    let mut rng = rand::rngs::StdRng::seed_from_u64(0x2_4_2_4);
    let options = FastOptions {
        threads,
        images: None,
        time_limit: Some(Duration::from_secs_f64(secs)),
        target_length: None,
        max_length: None,
        stop: None,
    };
    let mut hist = [0u32; 64];
    let mut first_hist = [0u32; 64];
    let (mut first_time, mut nodes, mut exhausted) = (0.0, 0u64, 0);
    let (mut phase, mut roots) = ([0u64; 3], 0u64);
    for _ in 0..n {
        let c = Cube::random(&mut rng);
        let start = std::time::Instant::now();
        let mut first: Option<(usize, f64)> = None;
        let r = solver.solve_tasks(&c, &tasks, &options, &mut |s| {
            if first.is_none() {
                first = Some((s.len(), start.elapsed().as_secs_f64()));
            }
        });
        let len = r.solution.expect("a solution within the time limit").len();
        let (fl, ft) = first.unwrap();
        hist[len] += 1;
        first_hist[fl] += 1;
        first_time += ft;
        nodes += r.nodes;
        roots += r.phase3_roots;
        for (p, q) in phase.iter_mut().zip(r.phase_nodes) {
            *p += q;
        }
        exhausted += usize::from(r.exhausted);
    }
    let mean = |h: &[u32]| {
        h.iter()
            .enumerate()
            .map(|(i, &c)| i as f64 * f64::from(c))
            .sum::<f64>()
            / n as f64
    };
    let show = |h: &[u32]| {
        h.iter()
            .enumerate()
            .filter(|(_, c)| **c > 0)
            .map(|(i, c)| format!("{i}:{c}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    println!("{n} states, {secs} s, {threads} threads, layout {layout}");
    println!(
        "first solution: mean {:.2} moves after {:.1} ms   [{}]",
        mean(&first_hist),
        first_time / n as f64 * 1e3,
        show(&first_hist)
    );
    println!(
        "final:          mean {:.2} moves   [{}]",
        mean(&hist),
        show(&hist)
    );
    println!(
        "{:.1} Mnodes/s per state, {exhausted} exhausted",
        nodes as f64 / n as f64 / secs / 1e6
    );
    println!(
        "nodes per phase {:.1}% / {:.1}% / {:.1}%, KI roots {:.1}% of phase-2 nodes",
        100.0 * phase[0] as f64 / nodes as f64,
        100.0 * phase[1] as f64 / nodes as f64,
        100.0 * phase[2] as f64 / nodes as f64,
        100.0 * roots as f64 / phase[1] as f64
    );
}
