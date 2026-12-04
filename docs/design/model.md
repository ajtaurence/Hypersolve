# Puzzle model (M1)

Conventions in `crates/hypersolve-core`. Everything is derived from one formula,
`geometry::cell_rotation`, and checked against the slow `oracle::Oracle`.

## Positions
Position index bits 0–2 are set when x, y, z are negative; bit 3 is set when w is
positive. Position 0 is RUFI, position 15 is LDBO (the reference piece). Faces:
R/L = ±X, U/D = ±Y, F/B = ±Z, O/I = ±W.

## Twists
A twist of the cell with normal `n` about direction `d` (sum of 1–3 neighbouring
normals) is the clockwise 90°/180°/120° rotation about `d`, where clockwise is
taken in the cell's 3-space oriented so `(b1, b2, b3)` is right-handed when
`det(b1, b2, b3, n) = -1`. This reproduces the previous implementation's
conventions (`RU` maps +W→+Z; `RUFO` = `RO` then `RU`), including its O-cell
reversal, without special cases.

`Twist` is stored in a normal form: `{2}X d` becomes a twist of the opposite cell
(this fixes the old `{2}` formatting bug), and `{1-2}` rotations live on the first
of R, U, F, O whose axis they fix. Equal twists compare equal.

## State
`Cube` is 16 bytes, one per position: piece (home) in the low nibble, A4 orientation
in the high nibble. Orientation of a piece with rotation `g` from home `h` at
position `p` is `c_p⁻¹ ∘ g ∘ c_h`, where `c_x` is the diagonal sign flip from RUFI
to `x` (composed with an x/y swap when it is a reflection). A twist then
left-multiplies the orientation of each moved piece by a per-position A4 element.

A4 index = `4·c + k` for the element `k ∘ c` (k ∈ K4, c ∈ {id, (123), (132)}):
low two bits are the K4 part, the rest the C3 quotient.

Reachable states: LDBO solved, even permutation of the other 15 pieces, C3 parts
summing to 0 mod 3, K4 parts free — 15!/2 · 4^15 · 3^14 states. `Cube::index` is a
bijection with `0..N_STATES` (mixed radix: even-perm rank, K4 digits, 14 C3 digits).

## Generators
92 moves: twists of I, R, U, F (the cells not containing LDBO), 23 each, ordered
per cell as quarter turns, edge half turns, corner turns, face half turns.
`moves::normalize_twist` reduces any physical twist to a generator plus a frame
change: a twist of a cell containing LDBO equals a whole-puzzle rotation followed
by the inverse twist of the opposite cell. Any frame is at most two `{1-2}` twists.

## Verified
- Sphere sizes 1, 92, 6150, 381216, 23379007 for depths 0–4 (depth 4 is an ignored
  test, 2.4 s in release).
- Fast model = oracle on random generator sequences; random physical sequences
  (all cells and layers) reduce to generators + frame exactly.
- Standard and MC4D notation round-trip for every twist.

## Differences from the old implementation
- MC4D output still writes face half turns as two quarter turns, but a scramble is
  now checked by comparing states, not tokens.
- The `Cube` display string (`15 hex : 15 base-12`) uses this crate's A4 encoding;
  it is not the research project's key format.
- Scramble *sequences* (solve a random state, invert) wait for the M5 solver;
  `Cube::random` and `Cube::from_index` are in place.
