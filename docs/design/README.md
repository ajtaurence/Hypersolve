# Design notes

How Hypersolve works and why, with the measurements behind the choices. Unless a note
says otherwise, they were made on a Ryzen 7 PRO 250 (Zen 4, 8 cores, 16 threads,
AVX-512).

| Note | Topic |
|---|---|
| [model.md](model.md) | Puzzle model, conventions and generators |
| [symmetry.md](symmetry.md) | Frames, inversion, and one representative for each symmetry class |
| [kernels.md](kernels.md) | SIMD move application and choosing a kernel at runtime |
| [tables.md](tables.md) | Coordinates, distance tables, the class ball, the cell filter and the file format |
| [fast-solver.md](fast-solver.md) | The three-phase solver, and what did and didn't make it faster |
| [optimal.md](optimal.md) | Optimal and n-shortest search, lower bounds, and bounds from both ends |
| [goals.md](goals.md) | Partial goals: paintings with blanks, and tables made for each problem |
| [app.md](app.md) | The desktop app |
| [background.md](background.md) | Facts carried over from earlier research on the puzzle's God's number |

Some terms used throughout:

- **STM**: the slice-turn metric, where any twist of one cell counts as one move.
- **G ⊃ H1 ⊃ KI**: the subgroups the fast solver goes through on its way to solved.
- **Class**: a state together with its rotations, reflections and inverse, which are
  all the same distance from solved.
