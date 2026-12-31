# Fast solver

Crate `hypersolve`, module `fast`. Measured on a Ryzen 7 PRO 250 (8 cores, 16
threads, AVX-512) with the tables memory-mapped from disk.

A search starts in three phases, which give a solution at once and one of about 20 in a
quarter of a second. Then a two-phase search takes over (its own section below), which
finds solutions about a move shorter. The sections before it describe the three phases.

## Subgroup chain
`G ⊃ H1 ⊃ KI ⊃ H3`, from the God's-number research:

| Group | Condition | Moves | Size |
|---|---|---|---|
| G | LDBO fixed | 92 | 3.36e27 |
| H1 | every K4 part zero | 44 | 3.13e18 |
| KI | H1, cells separated, O pieces untwisted | 28 | 2.22e11 |
| H3 | every orientation zero, cells separated | 12 | 1.02e8 |

The move-set sizes are computed by `subgroup::{h1,ki,h3}_moves` and tested.

## Candidate phase tables

All BFS layer counts match the research where it has them (K4, H1/KI, H3).

| Table | Coordinate | Moves | Radius | Mean | Size | Build |
|---|---|---|---|---|---|---|
| G → H1 | K4 orientation (2^30) | 92 | 8 | 6.50 | 256 MB Mod3 | 11 s |
| H1 → KI | I/O occupancy × O twists (14 073 345) | 44 | 8 | 6.60 | 7 MB | 1.1 s |
| H3 | permutation (101 606 400) | 12 | **21** | 16.19 | 24 MB Mod3 | 5 s |
| KI bound | permutation (101 606 400) | 28 | 17 | 12.25 | 51 MB capped | 10 s |
| KI bound | I pieces: perm × twist (88 179 840) | 28 | 17 | 12.93 | 44 MB capped | 5 s |
| KI bound | O perm × I twists (11 022 480) | 28 | 18 | 12.40 | 5.5 MB capped | 0.8 s |

"Capped" Nibble tables stop the BFS at depth 14; the value 15 means "at least 15",
which is still admissible.

The phase depths on random inputs are:

- **Phase 1**, over 2000 random states: 2% need 5 moves, 46% need 6, 51% need 7.
- **Phase 2**: a random H1 state lands in a uniformly random H1/KI coset, so its depth
  follows the table's distribution, with a mean of 6.6.
- **Phase 3**, over 200 random KI states solved optimally with max(three KI bounds):
  depths run 11–18 with a mean of 15.9. A solve visits 4.2e5 nodes and takes 18 ms on
  one thread. At the root, the heuristic is about 1.5 moves under the optimum.

**Why KI rather than H3** as the final group. H3 has diameter 21 and mean
16.2 under its 12 moves, and reaching H3 from H1 adds up to 10 moves past KI (the
KI/H3 radius). KI's final phase has a similar mean, 15.9, and phase 2 is no longer.
Putting more of the work into the last phase, where the search is optimal, is what
helps. A greedy first solution is about 6.5 + 6.6 + 15.9 ≈ 29 moves, and the joint
search below brings that into the low 20s.

## Search
Each worker searches one *image* of the state: its conjugate by a frame, or the
conjugate of its inverse. Solutions are mapped back with `unmap_twists` and verified
on the original state before they are reported.

### Which images are different searches
For a random state, each of the 384 frames gets
its optimal phase-1 paths and their optimal phase-2 continuations, mapped back to the
original frame. The structure was the same for all four states tried:

- **4 phase-1 classes of 96 frames.** The class is the axis that plays W. All frames
  in a class enumerate exactly the same phase-1 paths.
- **24 phase-2 classes of 16 frames.** Each phase-1 class splits in 6. A class is set
  by the slot holding `w`, its sign, and the slot holding `z`; the other signs and
  the order of x and y don't matter (`fast::image_class`, verified against the
  measured classes). Frames in one class produce identical sets of KI states, so
  their searches are the same search in different orders.

With inversion that makes **48 distinct searches**. `fast::distinct_images` returns one
image per class, ordered so that every 8 consecutive images cover the four phase-1
classes with and without inversion.

The first implementation chose "the next rotation per axis", which put its threads
9–16 in the same classes as threads 1–8. That is why 16 threads were no better than 8.

### Frames or partitions
With more threads than wanted images, an image's search can be *partitioned*. Each
worker enumerates the cheap phase-1 paths but only expands the phase-1 endpoints
`i ≡ part (mod parts)`. Measured over 100 states at 1 s (mean moves):

| Layout | 8 threads | 16 threads |
|---|---|---|
| one distinct image per thread | **20.70** | **20.58** |
| half the images, each partitioned in 2 | 21.04 | 20.71 |
| half the images, each duplicated in another frame of its class | 21.18 | 21.02 |
| 2 images × 4 partitions | 21.41 | |
| 1 image × 8 partitions | 21.60 | |
| (1 thread: 22.16) | | |

- **Distinct images win.** Each class sees the phases differently, so its tables
  give different values and lead to different solutions.
- **Partitioning beats duplicating.** A same-class duplicate does explore in a
  different order, so it acts as an unsynchronized random partition, and it helps
  early. But it eventually repeats the other worker's work, and under SMT it takes
  cycles from distinct images: 16 threads with duplicates were worse than 8 distinct.
- **Shared phase 1 is not worth exchanging.** Classes that share phase 1 would only
  be sharing phase-1 enumeration, which is under 1% of nodes. Classes that share
  phase 2 as well are simply not run twice. Beyond the best length (already shared),
  there is nothing cheap to exchange between workers.

The default (`FastOptions::images = None`) is one distinct image per thread,
partitioning only past 48 threads.

Within a worker the search runs in rounds of increasing *excess* r over the optimal
phase-1 depth d1 and phase-2 depth d2:

1. Split r as `a + (r − a)`, for every `a`.
2. Enumerate every phase-1 path of exactly `d1 + a` moves that first enters H1 at its
   end. Pruning uses the exact K4 distance, decoded from Mod3 along the path.
3. From each phase-1 endpoint, enumerate every phase-2 path of exactly
   `d2 + (r − a)` moves that first enters KI at its end. This uses the exact H1/KI
   distance.
4. Solve each phase-2 endpoint optimally in KI, by IDA* on the max of the three
   bounds, within the length left under the shared best.
5. Workers share the best length through an atomic. A solution shorter than all
   earlier ones is reported through a callback.

Moves never follow a move on the same cell, including across phase boundaries.
Within phase 1 and within phase 2, a `SequenceFilter` also removes redundant
sequences (see below).

**The first ordering was wrong.** Iterating `l2` upward for each phase-1 path spent the
whole budget extending the first phase-1 path: per worker, phase 1 visited 8 nodes and
phase 2 visited 1e6. That gave a mean of 23.0 over 20 states in 1 s; the excess rounds
gave 21.45.

### Throughput
Phase 2 is almost all of the nodes. Per child in the phase-2 loop (AVX-512 tier):

| Step | ns/child |
|---|---|
| original: apply + H1/KI rank (binomial loop) + lookup | 26 |
| branch-free gathers, chunked tables | 17 |
| + BMI2 `pext` rank, compiled with the tier's features | **8.6** |

- **Target features got lost.** The solver's search is recursive, so it never fully
  inlines into `dispatch`'s `#[target_feature]` function. Its body was compiled for
  baseline x86-64: every `apply` and `pext` was an out-of-line call and `count_ones`
  was a software loop. A build with `-C target-cpu=native` exposed this: `pext` alone
  had seemed useless, but there it halved the rank cost.
- **The fix.** `Kernel::enter` runs a closure inside a per-tier `#[target_feature]`
  trampoline, and each recursive step goes through it. The AVX-512 tier now also
  requires and enables BMI2 and POPCNT (present on every AVX-512 CPU).
- **Prefetching didn't help.** Ranking all 44 children and prefetching their table
  entries before reading any was slower (25 vs 31 Mnodes/s). Out-of-order execution
  already overlaps the misses.

#### Dynamic dispatch audit
The search loop has no trait objects. The kernel, coordinates and tables are static
generics. The only `dyn` calls are the solution callback (once per improvement) and
the BFS progress callback (once per layer). But two costs behaved like runtime
dispatch:

- **`DepthTable::get`** branched on the encoding chosen at runtime. It divided by a
  runtime entries-per-word (a real 64-bit `div`), and re-derived the slice through the
  owned-or-mapped storage enum and an `Arc<Mmap>`. Typed `NibbleView` and `Mod3View`
  handles (a plain slice with constant shifts), taken once per worker, cut a random
  probe from 4.7 to 3.3 ns. End to end: 30.6 → 46.8 Mnodes/s.
- **Lost target features** (above): solved by `Kernel::enter`, which is static
  dispatch into a per-tier trampoline.

#### Batching phase 2
`Kernel::then_batch` applies the allowed moves four per AVX-512 register.
`HiKiQuotient::rank_batch` ranks four children at once:

1. A per-lane prefix count of the O bytes indexes a `pshufb` table of base-3 weights.
2. Digit × weight is formed with masks, since digits are 0..2.
3. `sad` sums the bytes.
4. Only the occupancy rank stays scalar, as three L1 table lookups.

Generic code reaches the SIMD path through `Kernel::avx512()`, which is resolved at
compile time. The move lists for "after a move on cell X" are precomputed, so a batch
contains exactly the allowed moves.

| Phase-2 children (per child, inside `enter`) | ns |
|---|---|
| apply + rank one at a time (`pext`) | 4.7 |
| `then_batch` + `rank_batch` | **0.66** |
| … plus the table lookup | 3.5 (from 7.4) |

End to end: 46.8 → 69.3 Mnodes/s.

#### Phase-3 roots
46% of phase-2 nodes are KI states, where the phase-3 bound is checked. That check
ranked three KI coordinates with quadratic Lehmer loops and read three tables, two of
them about 50 MB (DRAM misses). Two changes:

- The bound is now read in order of table size and stops as soon as it exceeds the
  remaining budget, which most endpoints do.
- The Lehmer ranks use a bitmask and `popcnt`.

End to end: 69.3 → 85.9 Mnodes/s. The lookup into the 7 MB phase-2 table (about 3 ns,
L3) is now the largest per-child cost.

#### Descent masks
Counting phase-2 children showed where the time went. Each internal node evaluated
about 30 children, and only 1.9 (6%) survived. 98.4% of internal nodes had no slack:
moves left equal to the exact distance. At such a node, the only children that
survive are those that get one step closer to KI, so all the batched applying,
ranking and lookups mostly produced rejections.

A **descent table** (`hypersolve_tables::descent`) stores, for each of the 14.1M
H1/KI coordinates, a 44-bit mask of the H1 moves that lower the distance. It is
112 MB, built from the exact table in about 2 s, and saved like a depth table. A node
with no slack reads one mask, ANDs it with the moves allowed after the last cell, and
applies and ranks only the survivors. Nodes with slack (1.6%) keep the batched path.
Each node now carries its own rank, so a child's rank is computed once.

| Change | Mnodes/s (16 threads, 100 states) | Mean length at 1 s |
|---|---|---|
| batched children (before) | 93 | 20.58 |
| descent masks | 333 | 19.51 |
| root check through `enter` | 385 (noisy; about 320 with mapped tables) | |
| hot tables copied into huge pages | **355** | 19.49 |

- **Root check.** The KI root check ran as a separate function without the tier's
  features, so `lehmer`'s `count_ones` was a software loop. Inlining it into phase 2
  made the phase-2 body too large for LLVM to inline into its trampoline, which lost
  the features for all of phase 2. `phase3_root` now has its own `enter`.
- **Huge pages.** Table files are memory-mapped with 4 KiB pages, so a random probe
  into the 112 MB mask table also misses the TLB. Transparent huge pages here are
  `madvise`-only, so neither the mapping nor a plain `Vec` gets them.
  `make_resident` copies a table into anonymous memory with `MADV_HUGEPAGE`.
  `FastTables::load_with` does this for every table, but K4 only with the two-phase search:
  the three phases probe it only in phase 1. Load time is 80 ms with warm files.
- **Prefetching still doesn't help.** Prefetching the survivors' masks before
  recursing measured slower (285 vs 350 Mnodes/s), whether the children were stored
  or recomputed. Two hardware threads per core already hide the misses.

#### Losing the features again
After the descent masks, a profile showed `phase2::{closure#0}` as its own symbol,
with `then_impl`, `rank4` and `pext_impl` as out-of-line calls. The phase-2 body had
grown large enough that LLVM no longer inlined the closure into its `#[target_feature]`
trampoline, so the whole body was compiled for baseline x86-64 again. This is the
same failure as before, triggered only by code size, so nothing warns about it.

The fix is `#[inline(always)]` on the closure passed to `enter`. Stable Rust allows
it on a closure in argument position:
`k.enter(#[inline(always)] || self.phase2_body(c, x, h, left))`. Every `enter` call
in the solver now does this, and `Kernel::enter`'s documentation asks for it.
372 → 420 Mnodes/s.

Two smaller changes, and one that did not help:
- The slack path (under 2% of nodes) moved to its own out-of-line function with its
  own trampoline. Its 1 KiB of child arrays no longer sits on every stack frame.
- Nodes one move from KI check their KI children as roots directly rather than
  recursing (about 424 Mnodes/s).
- Handling the nodes two moves from KI inline as well was no faster on one thread
  (45–48 vs 48–49 Mnodes/s), so it was dropped.

Per node, on 16 threads (`perf stat`):

| | Cycles | Instructions | Branch misses | LLC misses |
|---|---|---|---|---|
| batched children | 620 | 1270 | 0.67 | 1.5 |
| descent masks, inlined | **129** | **216** | 0.11 | 0.23 |

What remains is the recursion itself (a call, a trampoline and the closure's capture,
roughly 20%) and about 0.23 last-level cache misses per node. Those misses come from
the 112 MB mask table and the large KI tables at roots.

#### Symmetry reduction of phase 2 (not viable)
The plan was to shrink the mask table by the 16 frames of a phase-2 class, to about
7 MB, which fits in L3. Measured:

- 96 frames preserve H1 and 16 preserve KI as sets. Yet only **2** frames (the
  identity and one reflection) act on the H1/KI coset coordinate.
- The reason is renormalization. Conjugating by a frame that is not an automorphism
  moves the reference piece, and the correcting whole-puzzle rotation depends on the
  state. So states in one coset can land in different cosets. Only automorphisms,
  which need no correction, act; of the 24 automorphisms, 6 preserve the H1 move set
  and 2 act on the coordinate.
- The phase-2 classes of images above are a different statement. Those 16 frames give the same
  *whole searches* after mapping solutions back, not the same table entries.

A factor of 2 (56 MB) would not fit in cache either. To bound what a smaller table
could gain at all, one extra independent random probe into the mask table per node
cost 9% (47.6 → 43.4 Mnodes/s on 1 thread, about 440 → 410 on 16). The real probe is
on the critical path, so it costs more than that, but the mask misses are clearly
not most of the remaining time. Phase-2 throughput now has no single dominant cost.

Overall the node rate went from about 2 Mnodes/s (first version) to 31 (features,
`pext`) to 86 (batching, typed views) to **about 420 Mnodes/s** on 16 threads in short runs (375 sustained).

#### Redundant sequences
Phase 2 enumerates every path of a given length to KI, and many are the same path
with commuting or otherwise related moves reordered. Over H1's 44 moves, banning
every window of three moves that equals a shorter or lexicographically smaller
sequence (`hypersolve_core::sequence::SequenceFilter`; see `optimal.md`) cuts the
branching factor from 33 to **22.4**: paths of 6 moves drop to 33% and paths of 8 to
20%. Phase 1 uses the 92-move filter (69 → 61.9). The filter's state (the last two
moves) is carried down the phase-2 recursion, and at the start of phase 2 the
same-cell rule against phase 1's last move still applies. A rewritten path can enter
KI earlier than the original, but that endpoint is still reached by a shorter
phase 2, so no total length is lost.

| | Mnodes/s (16 threads) | KI roots / phase-2 nodes | Mean at 1 s (200 states) |
|---|---|---|---|
| same-cell rule only | 454 | 46% | 19.60 (1000 states) |
| sequence filter in phases 1 and 2 | 306 | 37% | **19.08** |

The node rate falls because the nodes removed were mostly cheap duplicates; what
counts is that more distinct KI roots are reached per second. 19.08 at 1 s is what
the previous version reached in about 3–10 s.

## Results
Random states (seeded), 16 threads, one distinct image per thread. The columns are
the version with descent masks, the version before them (86 Mnodes/s), the version
with distinct images and the target-feature fix (31 Mnodes/s), and the first version.
The sequence filter and the near table came later and improved 1 s to **19.05**.

| Time limit | States | Mean length | Distribution | Before masks | Distinct images | First version |
|---|---|---|---|---|---|---|
| first solution | 1000 | 27.63 after 0.5 ms | 19–32 | 27.64 | 27.55 | 27.68 |
| 0.1 s | 40 | 20.05 | 18–22 | 20.75 | 21.25 | 22.07 |
| 0.3 s | 40 | 19.85 | 17–22 | 20.23 | 20.70 | 21.62 |
| 1 s | **1000** | **19.60** | 16: 5, 17: 14, 18: 82, 19: 278, 20: 519, 21: 102 | 20.16 | 20.43 | 21.18 |
| 3 s | 40 | 19.25 | 16–20 | 19.65 | 19.88 | 20.98 |
| 10 s | 40 | 18.57 | 16–20 | 19.25 | 19.57 | 20.65 |

The node rate is 375 Mnodes/s on 16 threads, averaged over the whole 17-minute run of
1 s solves (short runs reach 420; the CPU clocks down under sustained load). With
1 thread it is 48.4 Mnodes/s (mean 20.89 at 1 s over 100 states), and with 8 threads
it is 292 (mean 19.71).

Run `cargo run --release -p hypersolve --example bench_fast -- <states> <seconds>
<threads>` to reproduce; the state set is fixed by a seed.

## Heuristics beyond the phase tables

### Piece-subset tables for H1 (rejected)
The idea was to prune phase 2 by the *total* remaining length, which needs a lower
bound on the H1 → solved distance. Pattern databases of ordered positions plus C3
twists for a subset of pieces, built under the 44 H1 moves:

| Pieces | Radius | Mean | Size | Build |
|---|---|---|---|---|
| 5 (`01234`, `89abc`) | 8 | 6.4–6.7 | 41 MB | |
| 6 (`012345`) | 9 | 7.46 | 1.25 GB | 78 s |
| 6 (`89abcd`) | 9 | 7.72 | 1.25 GB | 123 s |

On 9,576 phase-1 endpoints, the max of every bound (phase-2 depth, C3, both 6-piece
tables) averaged 7.9. Pruning would need about 12–13. Every twist moves 8 of the 16
pieces, so a small subset sees nearly every move and its distance stays shallow.

### Merging phases 1 and 2: G → KI
Phases 1 and 2 have small exact tables, so we asked whether merging them helps. On
16 random states, optimal G → KI by IDA* over all 92 moves with
h = max(exact K4 distance, H1/KI coordinate under 92 moves):

| Prefix | Mean length |
|---|---|
| Three-phase, d1 + best d2 at optimal d1 | 11.62 |
| Optimal G → KI | 9.94 (15 × 10, 1 × 9) |

The H1/KI coordinate under 92 moves has radius only 6, so h is at most 7 against a
target of 10. Each optimal prefix cost about 1e7 nodes (0.3–41 s on one thread,
unbatched). The three-phase solver can make up part of the 1.7-move gap with excess
in phase 1, and it generates many prefixes per second where two-phase finds one.
Two-phase pays off only with a much stronger G → KI bound, such as a sym-reduced
K4 × H1/KI table. Its exact pair space has 2^30 × 1.4e7 entries, too large to store
directly.

### KI distance distribution and ball filters
An exact KI table would hold 2.2e11 entries: 55 GB at 2 bits, or about 3.5 GB if the
16 frames that preserve KI reduce it. They preserve KI as a set, but whether they
preserve KI distance after renormalization is not verified; they do not act on the H1/KI coset coordinate. Neither fits a 10 GB machine. The alternative is
to store only the *ball* of radius r around the goal, in fuse filters at about 9 bits
per state. A filter miss proves the distance is at least r + 1. A false positive is
caught when the solution is checked.

To size r we needed the KI distance distribution. It comes from solving uniform
random KI states exactly by IDA* on the max of the three phase-3 tables (50,000
states, about 50 ms each). Shells up to 9 are exact, from BFS over hashed states
(depth 9: 1.07 GB, 7 s). Deeper rows are estimated as the sampled fraction × 2.22e11:

| d | States at d | Ball ≤ d | Filter (9 bits/state) | Mean bound with ball |
|---|---|---|---|---|
| 8 | 3,075,284 | 3,914,312 | 4 MB | 13.54 |
| 9 | 13,661,476 | 17,575,788 | 20 MB | 13.54 |
| 10 | ≈ 6e7 | ≈ 8e7 | 90 MB | 13.55 |
| 11 | ≈ 2.7e8 | ≈ 3.5e8 | 390 MB | 13.57 |
| 12 | ≈ 1.1e9 | 1.4e9 | 1.6 GB | 13.70 |
| 13 | 3.7e9 | 5.2e9 | 5.8 GB | 14.13 |
| 14 | 1.4e10 | 1.9e10 | 21 GB (1.3 GB with 16 frames) | 14.89 |
| 15 | 4.0e10 | 5.9e10 | 66 GB (4.1 GB with 16 frames) | 15.62 |
| 16 | 7.6e10 | 1.35e11 | | 16.02 |
| 17 | 6.9e10 | 2.0e11 | | |
| 18 | 1.8e10 | | | |
| 19 | 3.6e8 | | | |

A uniform KI state is at mean distance 16.10, and the current max-of-three bound
averages 13.54. Most states lie in shells 15–17, so only a ball of radius 14 or more
tightens the *mean* bound noticeably.

**The fast solver doesn't need the mean bound.** It needs a cutoff at its phase-3
budget, which is about 8–10 once a ~20-move solution exists. At those budgets the
current check is already nearly exact. Of 10,000 uniform states, none pass a budget
of 9, 45 pass a budget of 10 (none truly within it), and 261 pass a budget of 11
(11 truly within it). Phase 3 is under 0.1% of nodes. So a ball filter would not
speed up the fast solver as it stands:
- A near ball (r = 10–11, under 400 MB, buildable by BFS) makes phase 3 exact for
  budgets up to 11. That matters only for designs with long phase-3 budgets: early
  solutions, or a G → KI two-phase search with a suffix of 10–12.
- A far ball (r ≥ 14) would bring the bound within about 1 move of the truth. It
  needs the 16-frame reduction and an external-memory BFS (sorted frontiers on disk)
  to build. It is a candidate heuristic for optimal or bounds work inside KI, not
  for this solver.

A solution of about 20 moves is a prefix of about 11.6 plus a suffix of about 8.5,
while a random KI state is 16 moves from solved. Phase 2 has to find the few KI
roots per 10^4 that sit unusually close to the goal. Shorter solutions will come from
more prefixes per second, or from steering phase 2 toward such roots, not from
better phase-3 bounds.

## Where the solutions come from
Phase lengths of the final solution after 1 s (100 states, 16 threads, mean 19.14):

| | Optimal for its input | Taken | Excess 0 / 1 / 2 |
|---|---|---|---|
| phase 1 | d1 = 6.45 | 6.98 | 49% / 49% / 2% |
| phase 2 | d2 = 6.53 | 7.16 | 49% / 39% / 12% |
| phase 3 | | **5.0** | |

A uniform KI state is 16.1 moves from solved, yet the winning KI roots are
about 5 away. The search is a hunt for the rare roots near solved; phase 3 is
almost free once one is found. Measured ideas that did not help:

- **Choosing images by phase-1 depth.** Taking the 16 of 48 images with the smallest
  d1 for the state gave 19.23 against 19.08 with the fixed order (200 states).
  Shallow images cluster in few phase-1 classes; diversity matters more.
- **More images than threads.** 32 or 48 workers on 16 threads (each image its own
  worker): 19.15 and 19.08. No gain.
- **Optimal repair of windows.** Solving every window of up to 10 moves of the final
  solution optimally and splicing in shorter ones:
  18.87 → 18.83 at 0.07 s per state; windows of up to 11: 19.00 → 18.97 at 1.3 s.
  The solutions are already locally optimal, including across phase boundaries and
  in their suffixes (so the KI completion is rarely beaten by a general one).

### A near table for phase-3 roots
Counters at the root check (40 states): budgets are 2–5 for 85% of roots and at most
7 for 99.6%, and the O-permutation × I-twist table alone rejects 99.98% of roots,
nearly always with a value of 9 or more. Only 29,140 of its 11M entries are within 7.

| Change | Mnodes/s (100 states, A/B) | Root check share | Mean at 1 s |
|---|---|---|---|
| 5.5 MB Nibble table first | 278–288 | 22% | 19.16–19.19 |
| `NearTable` (entries within 7, hashed by rank, 512 KB) | 236–257 | 22% | same |
| keyed by two `pext`s instead of the rank | 289–290 | 11% | same |
| + rejection inline in `phase2_last` (no call) | **308–309** | | 19.13–19.15 |

- The table itself was never the cost: the 5.5 MB table stays in L3. The time was
  the rank (a Lehmer code over the seven O pieces). A hash needs no dense rank, so
  `KiOPermITwist::key_with` packs the bits the coordinate depends on (I twists by
  position, O homes) with two `pext` instructions, one-to-one with the rank.
- Halving the root check's share at first gained nothing: with two threads per
  core, the freed cycles went to phase 2, which waits on the 112 MB descent table.
  Removing the call (trampoline and register spills) for the common rejection is
  what showed up, about +9%.
- Budgets above 7 (0.4%) and the inner nodes of phase 3 use the full tables.

Over 200 states: **19.05** moves at 1 s and 322 Mnodes/s (before: 19.07–19.08, 306).

### Starting with a length cap
`FastOptions::max_length` prunes from the start as if a solution one move longer had
already been found. It does not get there sooner: over 40 states, the time to reach
18 moves or fewer was the same with the cap (14/40 within 3 s, 0.65 s on average when
reached), because without one the solver is down to about 20 within milliseconds.
It is for asking only for solutions under a length (nothing is reported above it).

## Two phases: G → H1 → solved
Module `two_phase`, used when `FastConfig::two_phase` is set (the default). The hunt for
rare states near solved works better in H1 itself, without going through KI: list paths
of exactly `a` moves to H1, and look each end up in a table of the states of H1 within
`b` moves of solved. A path and a hit make a solution of `a + b`.

**The table** (`hypersolve_tables::h1_ball`). States of H1 by distance under its 44
moves, as classes under the 384 frames and inversion. 192 of the 768 images of a state of
H1 are in H1 again.

| Distance | Classes |
|---|---|
| 5 | 67,717 |
| 6 | 1,196,659 |
| 7 | 22,597,932 |
| 8 | ≈ 4.39e8 (≈ 8.4e10 states, 2.7e-8 of H1) |

There is a set for each radius up to 7, of 16-bit tags in cache lines at 85% load: 56 MB
for 7. False hits (one in about 2000 lookups) are caught by following the sets inward.

**One lookup for a whole cell.** For radius 8 there is a filter (1.07 GB) of
`Cube::cell_hash` (`symmetry.md`) instead, a hash that ignores a twist of one cell. The
paths to H1 that differ only in their last move's rotation end in states that differ by
such a twist, so one probe answers for all of them: the 201,180 endings below fall into
25,542 groups, 7.9 to a group. 16% of probes hit by accident. The paths behind a hit are
then checked one by one against the filter on the other three axes, which needs no
separate set for radius 8 (keeping one took another 1 GB for the same results). The build
takes about 50 s.

**The odds.** Over the 8 distinct images (four choices of the W axis, with and without
inversion) there are about 2e6 paths of 8 moves and 1e8 of 9 (6e7 to 1.4e8). So
all paths of 9 moves should hit 2.5 times on average, for solutions of 17. Measured over
24 states: 2.1 hits, but clumped, since a state with one short solution often has more.
14 of the 24 had any.

**Listing paths.** Nearly all the time must go to the ends, so:
- The last three moves come from a list per K4 coordinate (201,180 sequences). The 400,710
  coordinates within 4 moves have a mask of the moves that lead to a listed one.
- The K4 coordinate after a move is linear in the coordinate, up to a constant. So all 92
  next coordinates are the XOR of five rows from a small table, and AVX-512 gathers read
  the distances of all of them.
- With 5 moves left, a 1 MB bit filter for "within 4" replaces the 256 MB table.
- Probes are made 64 at a time after prefetching.

Before the filter, every end was looked up by its `Cube::class_hash`, a third of the cost
of a representative:

| Prototype | Ends/s (16 threads) |
|---|---|
| plain moves and ranks | 33.5M |
| + masks at 4 moves | 38M |
| + rows and gathers | 44M |
| + class hash | 64M |
| in the library | about 90M |

**Rounds.** `a` goes up from 4. Some rounds add up to 4 moves of H1 to the ends: `a` moves
with `n` added cover solutions of `a + n + 8` whose second part is out of the table's
reach. The last added move is again covered by one probe per cell. Rounds with a small `a`
and moves added come before the long `a = 9`. Rounds that leave fewer than 5 moves to phase
2 are skipped, and when no round is left the three phases go on, so a search with a
length cap can still end by exhaustion.

**Results** (same seeded states, 16 threads):

| Time limit | States | Three phases | With two phases | 17 or fewer |
|---|---|---|---|---|
| 1 s | 50 | 18.96 | **17.40** | 6 → 40 |
| 3 s | 20 | 19.25 (40 states) | **17.10** | 17 |
| 10 s | 12 | 18.58 | **17.00** | 2 → 11 |

With one lookup per end, the two phases gave 18.24, 17.35 and 17.25. With that version, how
long the three phases lead hardly mattered: 1.2 to 6.4 thread-seconds all gave 18.28
to 18.30 at 1 s.

**Other subgroups.** Is H1 the right split? Every subgroup generated by choosing a
rotation group for each cell was tried: 5,493 choices up to symmetry, 61 different
groups. The rate of solutions of a given length follows from the group's order, its
moves and how many images are distinct. H1 is best among those whose phase-1 table fits
in memory (2^30 entries): an estimated 2.2 solutions of 17 a second at 1e8 ends a second.
Next is the group with 7 moves on every cell, with 0.8 and a table 290 times the size. Smaller groups
score higher on paper, but need phase-1 tables of 1e14 entries or more.

## Ideas
- A 2 GB filter with 3 bits a key (instead of 1 GB with 2) gave 17.11 instead of 17.26 over
  100 states at 1 s. That isn't much for another 1 GB of memory.
- A separate 128 MB filter for cell hashes within 7, for when only 7 moves are left, gave
  nothing (17.30).
- Ends whose distance to H1 in another view is too large could be dropped before the
  lookup. At 8 moves nearly all pass, so this needs a sharper bound.
- For the three phases, quality comes from distinct KI roots per second. Phase 2 is about 70% of the
  time, bound by random probes into the 112 MB descent table; the root check is
  about 10%.
