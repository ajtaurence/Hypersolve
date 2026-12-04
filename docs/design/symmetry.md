# Symmetry (M2)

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
state at depth ≤ 4 lies at the same depth. Conjugation matches the oracle for all
384 frames.

## Baseline speed (scalar, Zen 4, `research/m2-sym-baseline`)
| Operation | Time |
|---|---|
| apply move | 15.4 ns |
| conjugate | 40.9 ns |
| canonical (brute force, 768 conjugations) | 31.1 µs |

M3 targets: single-digit ns moves; a canonical key near the research project's
pivot-signature method (≈ 88 ns AVX-512, ≈ 150 ns scalar).
