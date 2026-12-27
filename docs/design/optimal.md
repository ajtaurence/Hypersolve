# Optimal solver and bounds

Crate `hypersolve`, module `optimal`. Measured on a Ryzen 7 PRO 250 (Zen 4, 8 cores
/ 16 threads, AVX-512, 16 MB L3, 10 GB RAM).

## Design
IDA* over all 92 moves, pruning redundant sequences with a `SequenceFilter`
(below): no move after one on the same cell, and no window of three moves that
equals a shorter or lexicographically smaller sequence.

- **Heuristic.** The largest of three tables built with all 92 moves (the only
  admissible kind; see `background.md`):

  | Table | Entries | Size | Max | Typical on random states |
  |---|---|---|---|---|
  | K4 orientation (distance to H1), Window from 5 | 2^30 | 256 MB | 8 | 6–7 |
  | H1/KI quotient, Nibble | 14.1M | 7 MB | 6 | 5–6 |
  | C3 orientation, Nibble | 4.8M | 2.4 MB | 7 | 5–6 |

  K4 is stored as a 2-bit *window* (`Encoding::Window { base: 5 }`): ≤ 5, 6, 7 or 8.
  That is all this search needs (leaves test ≤ 6, inner nodes prune at 8), and unlike
  a Mod3 table it can be read without knowing a neighbor's distance, which the
  symmetry views below need. The other two tables are checked at inner nodes after
  K4.
- **Symmetry views.** A leaf's conjugates, and its inverse's, have the same
  distance but different K4 coordinates (which axis plays W). After the plain K4
  test, seven views are tested in turn, and only leaves that pass all of them
  get a class key.
- **Class ball.** `hypersolve_tables::class_ball::ClassBall` holds every symmetry
  class (384 frames × inversion) within 6 moves of solved, with its distance:
  116.5M classes, 548 MB, built in 8.5 s (see `tables.md`).
  - Keys are `Cube::representative` (`symmetry.md`), about 0.2 µs each.
  - A node with at most 6 moves left is decided by one probe, so the search stops 6
    levels short.
  - At the level above, the children's cheap bounds are checked first, then their
    keys are computed and their buckets prefetched before any is read.
  - Solutions are completed by walking down the ball's distances. The ball can
    rarely report a state outside it (a 29-bit tag collision), so a tail counts only
    if it ends solved.
  - It replaced an exact ball of radius 4 (every state, 23.8M, 512 MiB), which
    `ExactBall` still provides and the tests use as an independent oracle.
- **n-shortest.** Iteration `d` enumerates every sequence of exactly `d` moves that
  solves the state and that the sequence filter allows, including tails that aren't
  geodesic, by stepping to any neighbor whose ball distance is less than the moves
  left. Solutions that differ only by short relations (commuting moves, and other
  equal windows of up to three moves) appear once. Results come in order
  of length, and the search stops after `max_solutions`.
- **Lower bounds.** A completed iteration with no solution proves the distance
  exceeds `d`. `OptimalResult::lower_bound` reports this when the time runs out, and
  `max_length` turns the search into a proof that no solution of that length exists.
- **Parallelism.** Each iteration is split into subtrees two moves deep (about
  6,000), which threads take from an atomic counter.
- **Throughput.** Children are generated in one `then_batch`, their K4 ranks computed
  with `pext`, and their K4 entries prefetched before any is read. At leaves each
  view stage conjugates all survivors in one call and prefetches their K4 entries,
  and the ball slots are prefetched the same way. All tables are copied into huge
  pages.

## How far does IDA* reach?
Scrambles grouped by optimal distance, 16 threads (`bench_optimal`). Nodes count
expanded nodes and probed leaves:

| Distance | Exact ball r = 4: nodes | time | Class ball r = 6: nodes | time |
|---|---|---|---|---|
| ≤ 4 | 1 | 0 | 1 | 0 |
| 5–6 | 31–1.0e3 | ≤ 1 ms | 1 | 0 |
| 7 | 1.4e4 | 1 ms | 90 | < 1 ms |
| 8 | 2.5e4 | 3 ms | 4.4e3 | 2 ms |
| 9 | 1.35e6 | 73 ms | 3.0e5 | 9 ms |
| 10 | | seconds | 1.2e7 | 0.41 s |

Nodes grow about 70–100× per move. Random states are about 20 moves from solved
(`fast-solver.md`), far out of reach: the heuristic stays around 6–7 whatever the
depth. Random states instead get proven lower bounds: 11 after 10 s and 12 after about 30 s on
every sampled state with the class ball alone (about 1e9 nodes), and **12 after about 8 s**
with symmetry views and the sequence filter (both below). That is weaker than the
God's-number research bounds, but it needs no precomputation beyond the tables.

Throughput steps with the exact ball (random states, 10 s, 16 threads):

| Change | Nodes in 10 s |
|---|---|
| first version (one child at a time) | 7.9e7 |
| batched children, prefetched K4 and ball probes, K4 in huge pages, ball at 71% load | 1.2e8 |
| division-free `decode_neighbor` (its `rem_euclid` was 40% of the time) | **1.46e8** |

With the exact ball the remaining cost was mostly the K4 lookup itself (25%). It is
a probe into a 256 MB distance table, not a move table: children are computed
directly by SIMD permutation composition and ranked with `pext`.

## The class ball
Stopping 6 levels short instead of 4 removes about 5,000× of the tree, but each leaf
now needs a class key.

| Key | Leaves a second (16 threads) | Full depth-11 pass on a random state (proves 12) |
|---|---|---|
| scalar | 2.5e7 | under 60 s |
| SIMD (`symmetry.md`) | 4.0e7 | 26–29 s (1.0–1.2e9 nodes) |

- **Scalar key profile.** Keys took 78% of the time and ball probes 10%.
- **SIMD key profile.** Keys take 58%, probes 15% and the search 23%.
- Scrambles at distance 9 solve in 9 ms, against 73 ms with the exact ball.
- The search runs on all threads: each pass is split into subtrees two moves deep
  (about 6,000), which threads take from a shared counter.

| Ball | Content | Memory | Build |
|---|---|---|---|
| exact, r = 4 | 23.8M states | 512 MiB | — |
| classes, r = 5 | 1.95M classes | 9 MB | 0.13 s |
| classes, r = 6 | 116.5M classes | 548 MB | 8.5 s |
| classes, r = 7 | ≈ 7e9 classes | ≈ 33 GB | ≈ 10 min (never built) |

The radius is a choice (`OptimalConfig::ball_radius`, 4 to 7). Measured costs are in
[app.md](app.md).

## Symmetry views and redundant sequences

Counters in the depth-11 pass of a random state showed where the leaves went: 2.1e9 children at the last level, 55% passing
the K4 test, *none* removed by the H1/KI and C3 tables (their values never exceed 6
at a leaf), and all of the rest keyed, at 81 ns each, for essentially no ball hits.

**Views.** Distance is invariant under conjugation by the 384 frames and under
inversion, while the K4 coordinate is not: it depends on which axis plays W. So the
K4 distance of any conjugate of the leaf, or of its inverse, is also a lower bound.
Measured on random states:

| Views | States still ≤ 6 | K4 probes per leaf |
|---|---|---|
| the leaf | 48% | 1 |
| + frame 16 | 26% | 1.48 |
| + inverse, frames 16, 64 | 10% | 1.89 |
| + frame 64, inverse | 2.8% | 2.04 |
| only plain conjugates, any number | 7.5% (4 distinct axes) | |
| all 768 | 0.7% | |

Plain conjugates level off at the four choices of W; inverted views keep helping.
Inverted views can't be read from a Mod3 table, whose values need the exact
distance of a neighbor: `(Pm)⁻¹ = m⁻¹P⁻¹` is a neighbor of `P⁻¹` on the wrong
side. Hence the Window encoding, which is the same size. Conjugation goes through a
batched AVX-512 VBMI call (`Cube::images`), since the kernel tier lacks VBMI and a
single conjugation can't inline into the search; inverses come from the parent's
with one composition.

**Redundant sequences.** `hypersolve_core::sequence::SequenceFilter` allows a move
only if every window of up to three moves ending with it is the first sequence a
breadth-first search (in move order) finds for its state. Rewriting any window
that fails gives an equal sequence that is shorter, or as long and lexicographically
smaller, so this terminates, and some allowed sequence reaches every state at its
distance. At depth 3 it leaves exactly one sequence per state.

| Rule | Branching (92 moves) | Sequences of 5 vs same-cell rule | of 11 |
|---|---|---|---|
| no move on the last cell | 69 | 1 | 1 |
| + commuting pairs in order | | 0.966 | 0.918 |
| + all equal pairs | 66.8 | 0.880 | 0.726 |
| windows of three | **61.9** | **0.701** | 0.367 |

The sphere of radius 5 has 1.43e9 states; the filter leaves 1.46e9 sequences. A
depth-11 pass expands prefixes of 5 moves, so it has 30% fewer leaves.

| Depth-11 pass, random state | Leaves | Keys | Time |
|---|---|---|---|
| class ball alone | 2.1e9 | 1.16e9 | 26–29 s |
| + views | 2.1e9 | 1.4e7 | 9.5 s |
| + batched conjugation, inverses from the parent | | | 8.9 s |
| + sequence filter | 1.66e9 | 9e6 | **7.5 s** |

A depth-10 pass went from 0.32–0.41 s to 0.11–0.13 s. The profile is now the search
itself at 74% (children, K4 ranks and DRAM probes into the 256 MB K4 table) and
conjugation at 19%; keys are 3%. Fewer leaves, or a cheaper first filter than a DRAM
probe, are what is left.

## Bounds from both ends

`BoundsSolver` runs the fast solver and the optimal search at once. The fast solver
works down from above: every solution is an upper bound, and it keeps looking for
shorter ones. The optimal search works up from below: each IDA* pass it finishes
rules out a length. They stop when the bounds meet or on the time limit. Every
progress event carries the current best solution as a witness for the upper bound.

The two sides suit their ends. For states 14–20 moves out, the fast solver finds
solutions within a move or two of optimal in seconds, while an IDA* pass there would
take days; ruling a length out is something only the optimal search can do.

Thread split, 30 s per state, 16 threads (Zen 4). Each cell is lower..upper, and when
the bounds met, how long that took. "shared" gives both sides all 16 threads; the
others are fixed splits (fast/optimal). Measured before the symmetry views and sequence
filter, then again with them:

| State | shared (16/16) | split (8/8) | fast 1/4 (4/12) |
|---|---|---|---|
| scramble of 11 | 10..10 in 0.2 s | 10..10 in 0.4 s | 10..10 in 0.3 s |
| scramble of 12 | 11..11 in 14.1 s | 11..11 in 13.5 s | 11..11 in 9.2 s |
| random | 11..19 | 11..19 | 11..20 |
| random | 11..18 | 11..19 | 11..19 |
| random | 11..19 | 11..19 | 11..20 |
| *with both* | | | |
| scramble of 11 | 10..10 in 0.2 s | 10..10 in 0.1 s | 10..10 in 0.1 s |
| scramble of 12 | 11..11 in 3.2 s | 11..11 in 3.0 s | 11..11 in 2.2 s |
| random | 12..19 | 12..19 | 12..20 |
| random | 12..18 | 12..18 | 12..19 |
| random | 12..19 | 12..18 | 12..19 |

(Other scrambles in the run were shorter than 10 and met at once.) More optimal
threads meet sooner; more fast threads give a slightly better upper bound. Sharing
every thread is close to the best of both, so it is the default.

An attempt to stop the optimal side early, once its next pass was predicted not to
finish before the deadline, gave the fast side no measurable gain and lost the
11-move meeting above (a pass often finds its solution well before it would finish),
so it was dropped.

## Ideas
- **Fewer DRAM probes.** Each leaf costs at least one probe into the 256 MB K4
  window. A small cache-resident filter that rejects some leaves first would cut
  memory traffic, which now bounds the search.
- **Depth 12.** A full depth-12 pass now proves 13 on a random state in 475 s
  (2.1e9 keyed nodes, 16 threads), about 63× the depth-11 pass.
- A smaller K4 table: frames acting on the K4 coordinate (the pinned test finds a
  few) could shrink it to fit cache better. This needs a canonicalization per child.
- Bounds on random states stall at about 12..19 in 30 s: the lower side needs a
  pass at depth 12 (about 8 minutes), the upper side a better fast solver.
