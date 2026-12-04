# Kernels and E1: move application (M3)

Implemented in `crates/hypersolve-core/src/kernels/`; tested in `tests/kernels.rs`;
benchmarked in `benches/kernels.rs` (`cargo bench -p hypersolve-core`).

## Layout decision (E1)
Keep the **byte layout**: one state per 128-bit lane, byte `p` = piece (bits 0–3),
K4 part (bits 4–5), C3 part (bits 6–7). The key observation is that A4 = K4 ⋊ C3:

    (k₁∘c₁)(k₂∘c₂) = (k₁ ⊕ K4_ROT[4·c₁ + k₂]) ∘ (c₁ + c₂ mod 3)

so the 12×12 orientation product becomes two 16-entry `pshufb` lookups and an XOR.
Composing two states is one `pshufb` gather plus ~12 byte-lane ops, with no 144-entry
tables, `vpermi2b`, or 32-bit lanes. Because `vpshufb` works per 128-bit lane, a
zmm composes four states with four moves (or one state with four moves) at once.

The 32-bit-lane `vpermd` layout from the research project was not needed for move
application, so E1 did not build it. It may still pay off for canonical keys,
where the research project uses it.

## Dispatch
`kernels::Kernel` has three tiers, picked at runtime: `Avx512` (F + BW + VL), else
`Ssse3` (practically every x86-64 CPU, including those without AVX-512 such as most
Intel consumer parts and Zen 1–3), else `Scalar` (portable reference). The SIMD tiers
are token types created only after runtime detection; both share the same 128-bit
kernel. Code is written generically over
`Kernel` and entered through `kernels::dispatch`, which instantiates the AVX-512
version inside a `#[target_feature]` function so kernel calls inline.
`HYPERSOLVE_KERNEL=scalar|ssse3|avx512` caps the tier (`HYPERSOLVE_FORCE_SCALAR=1`
is a shorthand for `scalar`); CI runs the tests under every tier.

Generator states, inverses and orders are generated constants (`src/generated.rs`),
checked against the oracle derivation by a test (`UPDATE_GENERATED=1` regenerates).

## Results (Zen 4, single thread)
| Operation | Scalar | SSSE3 | AVX-512 |
|---|---|---|---|
| dependent chain of moves (DFS latency) | 8.1 ns/move | 5.8 ns/move | 6.0 ns/move |
| `expand`: all 92 children of a state | 6.9 ns/child | 1.03 ns/child | 0.40 ns/child |
| `then_many`: one move on a batch | 4.7 ns/state | 0.84 ns/state | 0.31 ns/state |
| conjugate (scalar tables) | 39 ns | — | — |
| canonical, brute force 768 images | 30 µs | — | — |

The chain is latency-bound, so the tiers converge there; the SIMD tiers differ in
throughput.

The scalar column is after replacing the 2D A4 lookup with a 4 KB `THEN_BYTE`
table (≈2× faster than M1/M2).

## Implications for search
- Generate children with `expand` (0.4–1 ns each) and filter afterwards, rather than
  applying moves one at a time down a DFS path.
- Move application is no longer the bottleneck; heuristic lookups (memory) will be.

## Not done in M3
- SIMD conjugation and a SIMD class key. M6 added a scalar class key
  (`Cube::representative`, `symmetry.md`), which is now most of the optimal
  solver's time, so these are the next kernels worth writing.
- SIMD inverse. The class key needs one only when its chosen pivot is in the inverse (under 2% of optimal search).
