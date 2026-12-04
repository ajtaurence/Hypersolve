# Tables, filters and bounds (M4)

Crate `hypersolve-tables`. Measured on a Ryzen (Zen 4, 16 threads, AVX-512),
about 10 GB RAM.

## Coordinates
`Coordinate { name, size, rank, unrank }`. A coordinate is usable for a distance
table under a move set only if it is *well defined* there: the child's coordinate
depends only on the parent's coordinate and the move. `coord::check_well_defined`
tests this on random states. The move set must also be closed under inverses
(pull steps search backwards).

| Coordinate | Size | Meaning |
|---|---|---|
| `K4Orientation` | 4^15 = 2^30 | K4 part of each orientation; solved set H1 |
| `C3Orientation` | 3^14 = 4 782 969 | C3 part of each orientation |
| `IoSeparation` | C(15,7) = 6435 | which positions hold O-cell pieces |

All three are well defined under all 92 moves.

**Symmetry does not come for free.** `coord::acting_symmetries` finds the frames S
with rank(X^S) a function of rank(X). Only **6, 8 and 6** of the 384 frames act on
K4, C3 and IO. Renormalization (re-fixing LDBO) moves piece homes, so per-position
coordinates are scrambled by most frames. Sym-reduced tables therefore need
coordinates designed around the frames that preserve the phase's subgroup. That work
is deferred to E2/M5; the pinned test makes any change visible.

## Distance tables
`table::build(coord, moves, encoding, options)` does a parallel BFS over coordinate
values:

- Encodings: `Mod3` (2 bits, the distance mod 3) or `Nibble` (4 bits, exact up to 14).
  Mod3 values are decoded incrementally in a search, since a child is within ±1 of its
  parent (`decode_neighbour`), or by descent at a root (`exact_depth`).
- Each layer is either **push** or **pull**, chosen by a cost model:
  - Push expands the frontier with atomic AND on the target words. It works from an
    explicit list while the list is under 2^24 entries, else from a table scan.
  - Pull lets each thread scan its own words for unreached entries with a neighbour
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

## Ball filters
`filter::FuseFilter` wraps xorf binary fuse filters (8- or 16-bit fingerprints) over
distinct u64 keys. It can be built in memory or memory-mapped from a file without
copying.

- A `BallBound` returns radius + 1 on a miss and 0 on a hit. It is sound because a
  filter has no false negatives.
- Keys are the canonical class (frames × inversion) hashed to 64 bits. The
  brute-force canonical form costs about 30 µs, so a fast canonical key (pivot
  signature) is needed before filters are used in searches.
- When building balls by class, expand both X and X⁻¹. Classes include inverses, and
  the neighbours of X⁻¹ are not conjugates of the neighbours of X. Expanding X alone
  gave 711 classes at depth 3 instead of 850.

| Filter | Bits/key | Measured FP | Probe, 1M keys (cached) | Probe, 64M keys (DRAM) |
|---|---|---|---|---|
| W8 | ≈ 9 | < 0.6% | 4.5 ns | 32 ns |
| W16 | ≈ 18 | < 0.01% | 5.7 ns | 33 ns |

The DRAM figures are for *independent* probes, which the out-of-order core overlaps.
A dependent chain of probes pays full latency (the research measured about 787 ns
with page misses). So searches should batch frontier probes.

## Lower bounds
`bound::LowerBound` is the one interface for heuristics:

- `TableBound` gives the coordinate distance. Nibble tables are a direct lookup; Mod3
  tables need a descent and are for roots only.
- `Max` takes the largest of several bounds.
- `BallBound` is the ball filter above.

A table built over restricted moves is admissible only in searches over those same
moves. Optimal search needs tables built with all 92.

## File format
A file is a 4096-byte header followed by a payload, so the payload is page-aligned
for `mmap`:

- The header holds the magic, version, kind, name, and a *fingerprint*: xxh3 of the
  generator definitions plus the coordinate's ranks of 64 fixed states. It also holds
  32 kind-specific parameters (size, encoding, layer counts), the payload length and
  xxh3, and an xxh3 of the header itself.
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
