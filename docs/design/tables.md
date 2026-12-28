# Tables

Crate `hypersolve-tables`. Measured on a Ryzen (Zen 4, 16 threads, AVX-512),
about 10 GB RAM.

## Coordinates
`Coordinate { name, size, rank, unrank }`. A coordinate is usable for a distance
table under a move set only if it is *well defined* there: the child's coordinate
depends only on the parent's coordinate and the move. `coord::check_well_defined`
tests this on random states. The move set must also be closed under inverses
(pull steps search backwards).

A table's distances are lower bounds only in searches over the moves it was built
with, or fewer. Optimal search needs tables built with all 92.

| Coordinate | Size | Meaning |
|---|---|---|
| `K4Orientation` | 4^15 = 2^30 | K4 part of each orientation; solved set H1 |
| `C3Orientation` | 3^14 = 4 782 969 | C3 part of each orientation |
| `IoSeparation` | C(15,7) = 6435 | which positions hold O-cell pieces (ranked through a 32K-entry mask table) |

The coordinates of the subgroup chain G ⊃ H1 ⊃ KI ⊃ H3 live in `subgroup` (see
fast-solver.md). Coordinates defined only on a subgroup are checked with
`check_well_defined_on`, using states and moves of that subgroup.

All three are well defined under all 92 moves.

**Symmetry does not come for free.** `coord::acting_symmetries` finds the frames S
with rank(X^S) a function of rank(X). Only **6, 8 and 6** of the 384 frames act on
K4, C3 and IO. Renormalization (re-fixing LDBO) moves piece homes, so per-position
coordinates are scrambled by most frames. Sym-reduced tables therefore need
coordinates designed around the frames that preserve the phase's subgroup. A pinned
test makes any change visible.

## Distance tables
`table::build(coord, moves, encoding, options)` does a parallel BFS over coordinate
values:

- Encodings: `Mod3` (2 bits, the distance mod 3), `Nibble` (4 bits, exact up to 14),
  or `Window { base }` (2 bits, the distance clamped to `base..=base + 3`, built by
  converting a Nibble build). A Window entry can be read without context, unlike
  Mod3, and is exact inside its window; the optimal solver kept K4 this way (base
  5) to bound symmetry views of a state (see `optimal.md`).
  A Nibble build stops after depth 14. Entries deeper than that keep the value 15,
  meaning "at least 15", which is still a valid lower bound. Such tables are *capped*
  (`beyond()` counts those entries).
  Mod3 values are decoded incrementally in a search, since a child is within ±1 of its
  parent (`decode_neighbor`), or by descent at a root (`exact_depth`).
- `near::NearTable` holds only the entries of a table within a small limit, in an
  open-addressing hash keyed by any value one-to-one with the rank. The fast solver
  keeps the 29,140 phase-3 entries within 7 this way (512 KB, in L2), keyed by two
  `pext`s (`fast-solver.md`).
- Each layer is either **push** or **pull**, chosen by a cost model:
  - Push expands the frontier with atomic AND on the target words. It works from an
    explicit list while the list is under 2^24 entries, else from a table scan.
  - Pull lets each thread scan its own words for unreached entries with a neighbor
    in the current layer. It needs no atomics and no list.
  - The cost model compares `layer·m` (push) with `unreached·min(m, size/layer)`
    (pull).
- Choosing pull for depth 6 by the plain "frontier > unreached" rule took the K4 build
  to 73 s; the cost model brought it to **11.2 s**.

Results:

| Table | Moves | Layers | Build | Size |
|---|---|---|---|---|
| K4 (phase 1: G → H1) | 92 | 1, 6, 159, 8114, 392430, 18449652, 503025048, 551865956, 458 | 11.2 s | 256 MB (Mod3) |
| C3 within H1 | 44 | matches the research histogram | < 1 s | 1.2 MB (Mod3) |

The K4 layers match the God's-number research exactly. That table needs 8 moves
without frame choice; with frame choice it needs 7.

Hot loops should use the typed views `DepthTable::nibble()` and `DepthTable::mod3()`.
These are `Copy` slices with constant shifts. The generic `get` branches on the
encoding and re-derives the storage on every call, and costs 4.7 ns per random
probe against 3.3 ns for a view.

## Class ball
`class_ball::ClassBall` holds every class within a radius of solved under the 92
moves (frames × inversion), with its distance. The optimal solver uses radius 5 or 4 to
finish solutions: 1.95M classes and 9 MB for 5. Radius 6 is 116.5M classes and 548 MB. File kind 5, `{name}-r{radius}-classes.hstab`.

- **Slots.** 32 bits: a 29-bit tag from the class hash (`symmetry.md`) and the
  distance in 3 bits. Buckets are 16 slots (one cache line), placed by the hash's
  high bits and probed linearly, at most 85% full.
- **Approximate in one direction only.** A class in the ball is always found, at no
  more than its own distance. A tag collision in a bucket chain returns the first
  slot, and slots are filled in order of distance. A state outside the ball is
  reported inside with probability about 2⁻²⁹ per slot compared. So a miss is
  proof, and a hit must be verified (the optimal solver checks that each tail ends
  solved).
- **Build.** Exact sorted layers up to radius − 1. All layers go
  straight into the tagged slots, one distance at a time and the last one as it is
  generated, so building needs little more memory than the table. Its size comes from
  the known layer counts.
  Neighbors of a class are those of its representative *and* of the representative's
  inverse: the neighbors of X⁻¹ are not conjugates of those of X, and expanding X
  alone gave 711 classes at depth 3 instead of 850.
- **Probes.** About 20 ns when cached, and 140 ns from DRAM if not prefetched. The
  solver looked up every leaf here before it had the cell filter, prefetching first.
- **Radius 7** would take 33 GB. The optimal solver can use a file of that sphere instead,
  read in order (`frontier::Frontier`, file kind 6; see `optimal.md`).

`h1_ball::H1Ball` (file kind 7) holds the classes of H1 near solved under its own moves,
for the fast solver's two-phase search (see `fast-solver.md`): exact-distance sets up to 7
moves, and a filter of cell hashes for 8.

## Cell filter
`cell_filter::CellFilter` (file kind 8, `stm-r{radius}-cells-{size}m.hstab`) is a blocked
Bloom filter of the `Cube::cell_hash` of every state within a radius under the 92 moves,
for all four axes and for the inverses. Each key sets 3 bits in one cache line. It tells for
all the twists of a cell at once whether any may lead within the radius, and never misses
one. Sizes and speeds are in `optimal.md`.

## File format
A file is a 4096-byte header followed by a payload, so the payload is page-aligned
for `mmap`:

- The header holds the magic, version, kind, name, and a *fingerprint*: xxh3 of the
  generator definitions plus the coordinate's ranks of 64 fixed states. It also holds
  32 kind-specific parameters (size, encoding, layer count, capped count, layers), the
  payload length and xxh3, and an xxh3 of the header itself. This is format version 2;
  version 1 had no capped count.
- Writes go to a temporary file, then fsync, then rename.
- On load:
  - a stale fingerprint, name or kind is reported as `Mismatch`;
  - corruption is reported as `CorruptHeader` or `CorruptPayload`;
  - `TableStore::depth_table` rebuilds on any of these.
- Files live in `$HYPERSOLVE_DATA_DIR`, else the platform data dir
  (`~/.local/share/hypersolve`). Names follow `<name>-<fingerprint>-<encoding>.hstab`.

| K4 table (256 MB) | Time |
|---|---|
| save | 0.12 s |
| map, no verify | 43 µs |
| map + xxh3 verify | 25 ms |

## Descent tables
`DescentTable` stores, for each value of a coordinate, a `u64` mask of the moves (at
most 64) that lower its exact distance by one. It is derived from an exact depth
table, and `TableStore::descent_table` saves it as file kind 3. In an IDA* node with
no slack, it replaces generating and looking up every child. For the H1/KI quotient
(44 moves) it is 112 MB, against 7 MB for the distances, and phase 2 runs about 3.5×
faster with it (see `fast-solver.md`).

`make_resident` (on both depth and descent tables) copies a mapped table into
anonymous memory advised to use transparent huge pages. That cuts TLB misses on
random probes into tables much larger than the TLB's reach.

