# Background from the God's-number research

Source: the separate `gods_number_2^4` research project. Numbers are quoted as
recorded there; re-verify before relying on them.

## Model
- 16 pieces, each with a position (0–15) and an A4 orientation (12 values,
  split as K4 ⋊ C3). Piece LDBO (index 15) is fixed by renormalizing whole-cube
  rotations, so states are counted up to rotation.
- Metric: STM, 92 generators (single twists of cells I, R, U, F; the 184 physical
  cell twists reduce to 92 after restoring the reference piece).
- |G| = 15!/2 · 12^14 · 4 = 3,357,894,533,384,932,272,635,904,000.
- God's number (STM) is in [16, 29]: G→H1 (K4 = 0) needs ≤ 7 with frame choice
  (8 without), and H1 ≤ 22.

## Test vectors
| Depth | Full states | Classes under the 384 frames (no inversion) |
|---|---|---|
| 0 | 1 | 1 |
| 1 | 92 | 4 |
| 2 | 6,150 | 61 |
| 3 | 381,216 | 1,571 |
| 4 | 23,379,007 | 67,883 |
| 5 | 1,430,914,934 | 3,816,460 |
| 6 | 87,535,710,056 | 229,117,557 |

Inversion folding roughly halves the class counts (research: 1,911,901 at depth 5;
our own counts are in [symmetry.md](symmetry.md)).

Known positions: `07bce952da61348:099366966966399` has distance exactly 14.

## Symmetry
- 384 signed-axis frames (192 reflections); with inversion, orbits have ≤ 768
  members. Only 24 frames are automorphisms of normalized states; the other 360
  renormalize and need move remapping.
- A frame does not automatically act on a coset coordinate — prove (test) the
  frame subgroup for every sym-coordinate.
- Canonical keys via pivot signatures cost ~1.09 frame images per call;
  88 ns AVX-512 / 153 ns scalar on Zen 4.

## Heuristics
- Tables must be built with all 92 moves to be admissible for optimal search;
  restricted-move tables are admissible only inside their own phase.
- Binary fuse filters over exact-distance balls are sound lower bounds: a miss
  proves distance > r; a false positive only weakens the bound. Radius-7 ball:
  7.09e9 orbit keys, 8 GB at 8-bit fingerprints. Hash keys need ≥ 52 bits beyond
  ~1e10 entries. Un-prefetched probes cost ~787 ns, so batch and prefetch.
- Pattern-database IDA* gives weak bounds on hard states (~6–7, ≤ ~11).
