# Symmetry

Implemented in `crates/hypersolve-core/src/symmetry.rs`, tested in
`tests/symmetry.rs`.

## Model
States are classes `Rot·X` (whole-puzzle rotations applied after `X` are ignored);
the representative is the one with LDBO solved. Distance from solved depends only on
the double coset `Rot·X·Rot`, which is why all of the following preserve it.

- **Frames.** The 384 signed-axis frames act by conjugation `X ↦ S X S⁻¹`. This is
  well defined on classes and is a group action:
  `conj(conj(X, S1), S2) = conj(X, S2∘S1)`. The representative is renormalized by the
  rotation `V` that re-solves LDBO, so the effective frame is `T = V∘S`. Conjugation
  by a rotation `R` is the same class as `X R⁻¹` ("rotate first, then scramble").
- **Automorphisms.** The 24 frames fixing LDBO (12 rotations, 12 reflections) have
  `V = I`; they map generators to generators (`Symmetry::conjugate_move`), so they
  can be used inside search without remapping.
- **Inversion** of the normalized representative. It does not commute with
  renormalized frames, but the 768 images `conj(X, S)` and `conj(X⁻¹, S)` still form
  a closed class (tested), so `Cube::canonical` is a class invariant.

## Fast class representatives
`Cube::representative` gives every member of a class the same state from the class.
It differs from `canonical`, but costs about 0.2 µs instead of 26 µs. Table builds use it to
tell classes apart exactly; lookups use the class hash below.

- **Pivots.** A frame `S` with `S(h) = 15` views the puzzle from piece `h`. The 384
  frames are the 16 pivots times the 24 axis permutations, and with inversion there
  are 32 pivots (16 in `X`, 16 in `X⁻¹`).
- **Pair codes.** For pieces `a` and `b`, the code is the smallest `(label,
  position, orientation)` of `b` over the 24 images with pivot `a`. It is a class
  invariant of the pair. It depends only on the parities of `a` and of its position,
  on the difference of the two positions and on the two orientations (tested). So it
  is tabulated for `b` opposite `a` (9 KB) and for `b` a neighbor of `a` (36 KB),
  one byte a code.
  - The first attempt left out the parities and failed: position frames are
    translations composed with a swap of x and y for odd positions.
- **Selection.**
  1. Keep the pivots whose opposite code is smallest (about 4.7 of 32).
  2. Of those, keep the ones whose sorted four neighbor codes are smallest (about
     1.1).
  3. Take the axis permutations that send the neighbors to labels in sorted code
     order. When the four codes are distinct there is exactly one, from a table.
  4. Conjugate by those frames and keep the smallest image (about 1.4 conjugations).
- **Why it is canonical.** Every step chooses frames from class invariants, so the
  candidate images are the same set for any member of the class. Tests check that
  all 768 images of random states and of short scrambles (often symmetric) give the
  same representative, and that the class counts match: depths 0–3 in tests,
  [1, 4, 39, 850, 34,255, 1,911,901, 114,576,766] for depths 0–6 from the ball build.

### SIMD version
`symmetry/x86.rs` runs the same selection with AVX-512 F/BW/VL plus VBMI and VBMI2
(Ice Lake and Zen 4 on), when the kernel tier is AVX-512. It returns exactly the
same representative, so ball files stay valid. Tests compare it with
`representative_scalar` on 4,400 states and piece by piece.

- **Poses.** Inverse positions come straight from the state's bytes. The state's
  own positions come from comparing all 16 bytes with all 16 pieces (four 64-byte
  compares) and `vpcompressb` of the matches.
- **Stage 1.** All 32 opposite-pair indices are computed in 16-bit lanes, then a
  vector minimum and compare give the pivot mask.
- **Stage 2.** The surviving pivots are compressed into a list, and their 4
  neighbors' indices are computed with `vpermb` lookups into the 32-byte
  pose arrays.
- **Table reads.** In both stages, indices are computed in vector registers but the
  bytes are read with scalar loads. 16-lane `vpgatherdd` cost about 40% of the key
  on Zen 4; scalar loads were faster.
- **Conjugation.** S4 is written as K4 ⋊ S3, with codes `4 s + k` chosen so that A4
  indices are their own codes. Then `α(p) ∘ o ∘ α(h)⁻¹` is two products of two
  64-entry `vpermb` lookups each. The renormalization is one SIMD composition.

| Key (Zen 4, one thread) | Scalar | SIMD |
|---|---|---|
| random states | 164 ns | 81 ns |
| 8-move scrambles | 185 ns | 91 ns |
| states near solved | 270–370 ns | — |

Building the pair-code tables on first use takes about 20 ms. An entry
comes from how one piece is turned relative to the other, under the frames that fit.

## Class hash
`Cube::class_hash` is a 64-bit invariant of the class that needs no representative. It
sums, over all 32 pivots, a mix of how the pivot piece sits relative to its four
neighbors, which no frame and no inversion changes.

- **Pair values from a formula.** The pair codes above depend on a table of 36 KB, read
  by 128 scalar loads. But write each piece's orientation as a permutation of the axes,
  with a transposition added for an odd home and for an odd position. Then for
  neighbors with frames `A` and `B`, the invariant is the axis between their homes, the
  difference of their positions seen from `A`, and `A⁻¹ B`, up to renaming the axes.
  That gives 39 values, exactly the partition the pair codes give (tested for every
  pair). All the products and tables fit in byte shuffles (`vpermb`, `vpermi2b`), 64
  pairs at a time.
- **Collisions.** Different classes can share a hash. Of the 1,947,050 classes within 5
  moves, 286 are lost to that; 5 million random states had no collision. So equal hashes
  aren't proof of equal classes, but different ones are proof of different classes, which
  is what lower bounds rest on. Builds therefore keep apart classes with exact
  representatives, and only the final lookup keys are hashes.

| Key | One thread | 16 threads |
|---|---|---|
| hash of the representative | 8.4 M/s | 81 M/s |
| class hash, pair codes from tables | 8.2 M/s | 65 M/s |
| class hash, formula | **21 M/s** | **215 M/s** |

**Cell hash.** `Cube::cell_hash(axis)` is the same for a state and for all its twists of
one cell. It is the inverse's half of the class hash, without the pairs of positions on
either side of the cell's boundary: a twist moves the cell's 8 pieces together, so only those
pairs change. Leaving out the state's own half, which it once had, makes it 1.7 times as
fast (three keys for 234M states/s instead of 136M, 16 threads), and the lower bound search
visits just as many nodes, so it tells states apart as well. Frames keep it (the axis
goes where the cell goes), and inversion doesn't, since it puts the twist on the other
side. A table of cell hashes tells at once whether any twist of a cell leads into it. Both solvers
end their searches with one (`fast-solver.md`, `optimal.md`).

## Solution mapping
If twists `P` solve `X`, then `map_twists(P, T)` (each twist conjugated by the
effective frame) solves `conj(X, S)`, and `unmap_twists` goes back. A generator
sequence solving `X` solves `X⁻¹` when inverted (`invert_sequence`). Physical twists
are then reduced to generators with `moves::to_moves`.

## Fast conjugation
Per frame: a position map `σ` and, per position, `α(p) = c_{σp}⁻¹ S c_p` in S4
(odd when `S` is a reflection). The new orientation is `α(p) ∘ o ∘ α(h)⁻¹` via a
24×24 S4 table; then one whole-puzzle rotation action, chosen by where LDBO landed
(16 × 12 table), renormalizes.

## Verified
| Depth | States | Classes, 384 frames | Classes, frames × inversion |
|---|---|---|---|
| 0 | 1 | 1 | 1 |
| 1 | 92 | 4 | 4 |
| 2 | 6,150 | 61 | 39 |
| 3 | 381,216 | 1,571 | 850 |
| 4 | 23,379,007 | 67,883 | 34,255 |

Frame-only counts match the research project exactly; every symmetric image of every
state at depth ≤ 4 lies at the same depth. Conjugation matches the slow model for all
384 frames.

