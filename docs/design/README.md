# Design notes

Committed findings that shape the library. Experiments themselves live in the
git-ignored `research/` folder; each note here records what was measured, on
what hardware, and the decision it led to.

| Note | Topic | Status |
|---|---|---|
| [background.md](background.md) | Facts carried over from the God's-number research | reference |
| [model.md](model.md) | Puzzle model, notation and generator conventions (M1) | implemented |
| [symmetry.md](symmetry.md) | Frames, inversion, canonical keys, fast class representatives, solution mapping (M2, M6) | implemented |
| [kernels.md](kernels.md) | Kernel layout, dispatch, E1 move-application results (M3) | implemented |
| [tables.md](tables.md) | Coordinates, BFS tables, fuse filters, file format, bounds (M4) | implemented |
| [fast-solver.md](fast-solver.md) | E2 phase decompositions, the three-phase fast solver, E11 redundant sequences (M5) | implemented |
| [app.md](app.md) | The desktop app: values, the node graph, node catalog, inspector (M8) | design |
| [optimal.md](optimal.md) | Optimal and n-shortest solver, bounds from both ends, E8 reach, E9 class ball, E10 thread split, E11 symmetry views and redundant sequences (M6) | implemented |

Planned experiments:

- **E1 Move kernels**: done, see kernels.md.
- **E2 Phase decompositions**: done, see fast-solver.md.
- **E3 Heuristic storage**: dense packed vs sym-reduced vs fuse/ribbon ball filters; bound quality, ns/probe, memory.
- **E4 Meet-in-the-middle radius vs memory** within 16 GB; is optimal solving of random states tractable?
- **E5 Parallel scaling**: independent threads vs a shared bound cache.
