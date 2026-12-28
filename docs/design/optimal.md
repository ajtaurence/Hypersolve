# Optimal solver and bounds

Crate `hypersolve`, module `optimal`. Measured on a Ryzen 7 PRO 250 (Zen 4, 8 cores
/ 16 threads, AVX-512, 16 MB L3, 10 GB RAM).

## Design
Depth-first search over all 92 moves, one length after another, pruning redundant
sequences with a `SequenceFilter` (below): no move after one on the same cell, and no
window of three moves that equals a shorter or lexicographically smaller sequence.

- **One probe for a whole cell.** The search stops 7 moves short. There, for each of the
  three cells that can turn next, one probe tells whether *any* of its 23 twists may lead
  within 6 moves of solved: `cell_filter::CellFilter` holds the `Cube::cell_hash`
  (`symmetry.md`) of every state within 6. So a node costs 3 probes instead of about 62
  children with a probe each. A miss is a proof.
- **Checking hits.** A state within 6 is in the filter for all four axes, and so is its
  inverse. So each twist behind a hit is checked on the other axes, in batches, and
  nearly none is left after that.
- **Finishing.** What is left is completed by walking down the distances of a
  `class_ball::ClassBall` of radius 5 (9 MB, `tables.md`). A tail counts only if it ends
  solved.
- **No other heuristic.** The distances to H1, the H1/KI quotient and the C3 orientation
  are at most 8, 6 and 7, so with 7 or more moves left they rule out almost nothing. Without
  those tables (278 MB) the search is about 10% faster.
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
- **Throughput.** Children are generated in one `then_batch`, the three keys of each are
  computed together, and their cache lines are prefetched before any is read. The tables
  are copied into huge pages.

**Sizes** (`OptimalConfig::table`), on one random state with 16 threads. The filter sets 3
bits a key:

| Table | Radius | Memory | Rules out 10 | 11 | 12 (proves 13) |
|---|---|---|---|---|---|
| Small | 5 | 17 MB | 0.34 s | over 12 s | |
| Medium | 6 | 0.55 GB | 16 ms | 0.74 s | 51 s |
| **Large** (default) | 6 | 1.1 GB | 12 ms | **0.32 s** | **23.5 s** |
| 2 GB, not offered | 6 | 2.2 GB | | | 25 s (a hotter run; Large took 26–31 s then) |
| *before: class ball and views* | 6 | 0.83 GB | 0.12 s | 7.4 s | 570 s |
| *before: with the radius-7 file* | 7 | 7.6 GB of disk | | 4.7 s | 39 s |

(The depth-12 passes of Medium and 2 GB still used the three heuristic tables.) The filter
builds in about 18 s. Every child of the sphere of radius 5 is inserted, repeats included,
since telling a repeat by its hash could lose a class.

The next sections are about the searches before the filter, which led here.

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

## Streaming a larger sphere from disk
The cell filter is now faster than this at every depth measured, without the file.

The class ball is probed at random, so it has to be in memory, and radius 7 would take
33 GB. Turned around, the search needs no random probes: list the leaves of a pass,
sort them by key, and merge them with a sorted file of the sphere
(`hypersolve_tables::frontier`, used when `OptimalConfig::frontier` is set). A pass of
depth d runs after d - 1 is ruled out, so a leaf r moves from the end of a solution is
at distance exactly r, and the file needs only that sphere.

Searching out from each class in the sphere instead would gain nothing: a class stands
for up to 768 states, and each would have to be compared with the leaves anyway.

- **File.** A key is the class hash (`symmetry.md`), cut to 12 bits of partition
  and an offset in a range 100 times the number of classes. Offsets are stored as gaps,
  a byte each (255 continues): 1.08 bytes per class. So 1% of leaves outside the sphere
  hit, and the search goes on from every hit; a miss is a proof.
- **Pass.** Threads list leaves (8 bytes: offset, root, last three moves) until half
  the memory is full. The next batch is collected while that one is sorted, merged and
  verified. Each batch reads the whole file.

| Sphere | Classes | File | Build |
|---|---|---|---|
| 6 | 1.16e8 | 125 MB | 4.4 s |
| 7 | 7.06e9 | 7.64 GB | 10.1 min (4.5 GB of memory) |

**Build.** Every neighbor of the layer before gets a key once: 2.1e10 keys for radius 7,
three for each class. Offsets are collected until memory is full, then sorted and merged
into the sphere so far, which is on disk in 64 pieces. That needs about 11.4 GB of free
disk. A first version kept a hash table of one part of the sphere at a time and went
over all the keys once per part, which took 31 min in 4 parts; the files are identical.
Keys were then hashes of representatives, and computing each once took 14.4 min; the
class hash brought that to 10.1.

Passes on one random state with the older key (a hash of the representative), 16 threads, on a laptop that slows to about 2.3 GHz under
long loads (all columns from the same day; an earlier depth-12 pass with the class ball took
475 s):

| Pass | Class ball | Radius-7 file, 3.5 GB | 6 GB |
|---|---|---|---|
| 11 | 9.4 s | 3.8–4.5 s | 2.6–4.5 s |
| 12 (proves 13) | 570 s | **68–72 s** | **62–68 s** |

With the class hash and 6 GB, the depth-12 pass takes **39 s** (one run) and depth 11 takes
4.7 s. The class ball search computes few keys and is no faster with it.

A radius-6 file is no use: the depth-11 pass took 33 s, since the K4 views already
reject 99% of leaves there without a key. At radius 7 they reject nothing, and every
leaf needs a key: 1.46e9 in a depth-12 pass.

With the older key, two thirds of the CPU time goes to listing leaves and their keys, 11% to verifying
hits and 5% to sorting. Keys alone run at 55 M/s once the CPU has slowed (78 M/s in a
3 s test), a floor of 27 s for the pass. Two things that did not help: skipping blocks
of the file by their sums (no change), and buffering a cache line per partition when
scattering leaves (42 against 38 M/s in isolation, so not used).

Checked: 147,373 random states at distance 7 are all in the file, 1.02% of a million
random states hit, and the solutions of length 11 of three states match the plain
search. `frontier_finds_the_same_solutions` does the same with a radius-5 file.

## A small filter before the K4 table: no
Each leaf costs at least one probe into the 256 MB K4 window. A filter that fits in
cache could hold one bit for each set of coordinates that agree except at some
positions, set when all of them are too far. Share of random states it rejects:

| Positions left out | Size | Over 5 | Over 6 |
|---|---|---|---|
| none | 128 MB | 98.3% | 51.4% |
| 1 | 32 MB | 93.5% | 14.2% |
| 2 | 8 MB | 80.6% | 0.7% |
| 3 | 2 MB | 53.8% | 0.0% |

Leaves are tested for over 6, where a table small enough to help rejects nothing.

## Ideas
- **Depth 13** would take about 25 minutes. A filter of radius 7 would need some 60 GB.
- **A faster sphere build.** Each class is generated three times on average; skipping
  neighbors known to be repeats would save keys.
- Bounds on random states are about 12..17 or 18 in 30 s: 12 is proven after about 1 s, but
  sharing the threads with the fast solver, 13 takes over 55 s (23.5 s alone).
