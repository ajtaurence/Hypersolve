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
