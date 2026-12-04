# Hypersolve

A highly optimized library (and, later, CLI) for solving the 2^4 Rubik's cube
in the slice-turn metric (STM).

> **Status:** ground-up rewrite in progress on the `rewrite` branch. The
> previous implementation is preserved at the `legacy-v1` tag.

## Goals
- True random-state scrambles.
- Fast near-optimal solving, multi-threaded.
- Optimal and n-shortest solutions; upper and lower bounds on optimal length.
- Algorithm search over equivalence classes of states (e.g. orientation only).
- AVX-512, SSSE3 and portable scalar kernels, selected at runtime.
- Fits in ~16 GB by default, with presets for smaller or larger machines.

## Layout
- `crates/hypersolve-core` — puzzle model, moves, notation, symmetry, SIMD kernels.
- `crates/hypersolve-tables` — coordinates, table generation, packed tables, filters.
- `crates/hypersolve` — solvers and the public API.
- `docs/design` — design notes distilled from experiments.
- `research/` — git-ignored local experiments.

## Fast solving
```rust
use hypersolve::{FastOptions, FastSolver, FastTables};
use hypersolve_tables::{store::TableStore, table::BuildOptions};

// About 470 MB of tables. The first run builds them in about 30 s and saves them to
// $HYPERSOLVE_DATA_DIR or the platform data directory; later runs load them in about 0.1 s.
let tables = FastTables::load(&TableStore::default(), BuildOptions::default())?;
let solver = FastSolver::new(tables);
let result = solver.solve(&cube, &FastOptions::default()); // 1 s, all cores
```
Random states average about 19.6 moves after 1 s (16 threads), and 20.05 after 0.1 s. See
`docs/design/fast-solver.md`.

## Optimal solving and lower bounds
```rust
use hypersolve::{OptimalOptions, OptimalSolver, OptimalTables};

// About 790 MB of tables (K4, two small 92-move tables, and every symmetry class
// within 6 moves of solved).
let solver = OptimalSolver::new(OptimalTables::load(&TableStore::default(), BuildOptions::default())?);
let best = solver.solve(&cube, &OptimalOptions::default()); // an optimal solution
let ten = solver.solve(&cube, &OptimalOptions { max_solutions: 10, ..Default::default() });
let bound = solver.solve(&cube, &OptimalOptions {
    time_limit: Some(std::time::Duration::from_secs(10)),
    ..Default::default()
}).lower_bound; // proven: the distance is at least this
```
States up to 10 moves from solved are solved optimally in under a second, and random
states get a proven lower bound of 12 in about 30 s. See `docs/design/optimal.md`.

## Bounds from both ends
```rust
use hypersolve::{BoundsOptions, BoundsSolver};

// Both solvers' tables, about 1.26 GB.
let solver = BoundsSolver::load(&TableStore::default(), BuildOptions::default())?;
let r = solver.solve_with(&cube, &BoundsOptions::default(), &mut |p| {
    // Called whenever a bound improves; `p.witness` solves the cube in `p.upper()`.
    println!("{} ..= {:?} after {:?}", p.lower, p.upper(), p.elapsed);
});
// r.lower is proven; r.solution is the best solution found (optimal if r.is_optimal()).
```
The fast solver works down from above while the optimal search rules out lengths from
below; they stop when the bounds meet or the time runs out (10 s by default).
