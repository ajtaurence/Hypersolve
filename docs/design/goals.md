# Partial goals

A goal says which colors each sticker may be (`hypersolve_core::Goal`), such as a painting
with blanks. A state meets it if it looks right after turning the whole puzzle some way.
`hypersolve::goal::GoalSolver` finds sequences to one.

The other solvers' tables hold distances to solved. A state can be far from solved and
one move from a goal, so they are no lower bounds here, and there are too many goals for
tables on disk. The solver makes its own for each problem, in 0.2 to 0.8 s.

## Backwards

Sequences are made from the end. A node is what a sequence `y` does to the solved puzzle, and
its children put a move before it. The piece that `y` brings to position `p` comes from one
position with one orientation (byte `p` of `y`), and a move before `y` changes that byte
whatever the others are. So each position can be followed by itself, and so can any few. Going
forwards that isn't so: what is at a position next depends on where the move takes it from.

The puzzle is turned so that the position with the fewest choices is the one the 92 moves
don't touch. Each choice there is one way to hold the start (at most 192), and a sequence works
if every position looks right in one of them (`Backward::matches`, a bit for each).

## From a goal to a goal

The start can be a goal too (`GoalSolver::between`). A sequence is right if some state that
meets the first ends up meeting the second. Each goal says which pieces each position may
hold, and how turned, leaving out those that no way of filling the other positions allows: if
all eight O stickers are painted, no blank can be O. A position looks right after `y` if some piece may
be both where it came from and here. That says nothing about all positions at once, so it only
gives bounds, and a sequence that passes is checked by looking for a whole state (`Towards`). There is
no `Near` table. So a state is used as the start where that does as well: if the start has painted all
that the goal is about (`Goal::stand_in`), and if just one end is open, from the other.

## Tables

- **`Bound`**: the fewest moves until three positions look right, for all 192³ triples of
  bytes. Breadth-first from the triples that are right already, which takes a few tenths of a
  second; layers over 400,000 are not expanded. The bound is the most of 8 such tables. Those
  with the largest distances are looked at first: another order can take twice as long.
  With 20 or 40 there were up to half as many nodes, but it took longer.
- **`Near`**: the states within 3 or 4 moves of the start, by what matters. If the goal
  wants all stickers of a color, or whole pieces, then wiping every other sticker blank
  loses nothing: a wiped state has to look exactly like the goal (`Goal::labels` finds out
  whether that is so). A hash of the wiped state is then equal to a hash of what a sequence
  wants before it, both sums over the positions (`Keys`). Few states differ once wiped,
  so the table goes far for loose goals, which are those the bounds say little about.
  Without it, the goal that every O or I sticker is on the O or I cell took over 4 s to
  get past 6 moves. With it, 7 are proven in 0.1 s.

## Two searches

- **`solve`** goes through one length after another, as the optimal solver does. With little
  left open, it hands over to that solver (see below).
- **`improve`** is a beam search: the children of the best 2^10 nodes of each length (then
  2^12 and so on), by the sum of the bounds, until one is in the `Near` table. After each
  width, while nothing of 9 or shorter is known, it spends as long again on filling in the
  blanks at random and having the fast solver go there. No such state is known to be
  better than another, so each only gets the start of the two-phase search, about a
  millisecond on one thread, and thousands are tried. Going on for 0.3 s with each found paths about
  2 longer. A state that comes up again is searched further. If there are at most 8, the
  full fast solver takes each in turn, for longer every time.

## Little left open

Some patterns say so much that no short sequence can be expected, but still leave too many to
go through: say, last layer algorithms that place six pieces and may turn the other two any
way. The tables here reach 4 moves from the start and there are 45 times as many nodes with every
move, so 9 moves take 10 s and 10 are out of reach. But there are only 3 ways to fill such a pattern in,
and the optimal solver's tables reach 7 moves for any one state. So `solve` lists all ways to fill in both
ends (if it is given that solver), up to 65,536 of them (`Fillings::all`), and has the optimal solver search each,
one length after another, from the length at which that takes less time. That is guessed from
the number of nodes: about 400,000 for each way up to 9 moves, 10^6 for 10 and 3 * 10^7 for 11, at
four times the speed. The optimal solver's tables are only loaded if it comes to that.

`bench_patterns` tries last layer algorithms, with the first layer kept. The rest is as described, with 3 random
cases of each and 4 s for either search. "One case" is what the fast solver finds for one random way to fill in the pattern:

| Pattern | Ways | Shortest | Proven | Found by `improve` | One case |
|---|---|---|---|---|---|
| Orient all eight | many | 7 | at once | 7 | 13–16 |
| Oriented; place four, the others anywhere | 324 | 8–9 | 0 to 0.3 s | the same | 11–13 |
| The same for five | 27 | 9–11 | 0.1 to 1.3 s | the same | 12–13 |
| The same for six | 3 | 10–12 | 0.3 to 1 s | the same | 10–13 |

Without handing over, none longer than 9 was proven.

Random states, 16 threads, searches of 2 s after the setup:

| Goal | Proven | Found |
|---|---|---|
| Color of one cell | 5–6 | the same, at once |
| O or I on either cell | 6–7 in 0.1 s | the same, at once |
| Colors of opposite cells | at least 8, so 8 | 8 in 0.1 to 0.7 s |
| Colors of two other cells | at least 8 | 9–15 |
| Colors of three cells | at least 9 | 14–17 |
| 4 pieces | 5 | the same, at once |
| 6 pieces | 7 | the same, at once |
| 8 pieces | 9 in about 0.1 to 1 s | 9, the same |
| 10 pieces | at least 9 | 12–14 |
| 12 pieces | at least 9–10 | 14–17, mostly 15 |
| 14 pieces | at least 9–10 | 16–17 |
