# The desktop app

## The idea

Nearly everything people want is one problem: **find short paths from one state to
another**, or bound how long the shortest is. So that is the window:

```
┌ From: start + twists ───────┐ ⇄ ┌ To: start + twists ─────────┐
├─────────────────────────────┴───┴──────────┬──────────────────┤
│                                            │ [Find paths]     │
│   the puzzle: From or To being edited,     │ limits           │
│   or a path being played                   │ Distance 9 to 11 │
│                                            │ paths found,     │
│   [timeline]                               │ shortest first   │
└────────────────────────────────────────────┴──────────────────┘
```

- **An end** (`Endpoint`) is a start (solved, painted or random) and twists after it. A
  sequence alone isn't a state, so there is always a start, solved unless chosen.
- **Solving** is To solved, the default.
- **Shortening** is From the twists' start, To the twists' end, so it needs no
  inverting. The Shorten button sets that up.
- **Scrambling** is From solved, To random. The random state comes from a seed that can be
  copied or typed (`hypersolve::scramble`), so a scramble is checked by putting its twists
  in From and its seed in To. The results say when the two are the same state, without a
  search. Edit → Find twists from solved sets up From solved for any end.
- **Continue from here** adds a path's twists up to its current step to From. A pattern stays
  a pattern.
- **Partial goals** are To painted with blanks, which can be any color
  ([goals.md](goals.md)). Its twists move the painted stickers and the blanks along. Forced
  colors count as painted.
- **Patterns** are From painted with blanks. A path starts from any one state that looks like it,
  and what wasn't painted is pale while it plays. Whatever the
  blanks really are, the painted stickers end up in the same places, so From with the last
  pieces' orientations painted and To solved gives algorithms that orient them. The
  search goes from To to the pattern, and the path is that backwards.
- **Both** can have blanks. A path is right if some state that looks like From is brought to one
  that looks like To. So a sticker painted in both has to agree, and all painted stickers together have to
  fit a real puzzle.
- **Nothing to do** is still a problem. The shortest path is empty, and those after it are ways
  to come back: from a pattern to itself, sequences that keep it and change the rest. As
  for any pattern, that is for one way to fill in the blanks: a blank sticker may take the
  place of a painted one of its color. Paths that look like To on the way are left out, since
  they are shorter ones in a row, or if only From is open, those that look like From again.
- **Painting** can start from the other end's look or, with Edit → Make into a painting, from
  the end's own, to erase what doesn't matter. Each end's painting has its own undo, apart from
  that of its twists.
- **Tools** on an end's twists (Edit menu): invert, mirror, merge and cancel, copy
  (Standard or MC4D), and Details (order, symmetry class, index and so on).

`Problem::query` is `To⁻¹` then `From` with To normalized (or a state and a goal, or two
goals), so a search's results stay valid however either end is held; `Problem::route`
turns a solution into physical twists of From. A path ends with a whole-puzzle rotation if To needs it to match
exactly, unless To is solved.

## Searching

`search.rs` runs both solvers at once, each on its own threads: the fast one finds
short paths, and the optimal one rules out lengths and lists the shortest. When the
two meet, the path is optimal and the search stops, unless more than one of the
shortest paths was asked for. Both obey the limits on path length and time. With a
length limit, the exhaustive search finishing without a path proves that none exists.

For a partial goal the two run `GoalSolver::improve` and `GoalSolver::solve_with_progress`,
with one set of tables made for the goal. The fast solver's tables are used too, and the
optimal solver's if the goal leaves little open ([goals.md](goals.md)).

Paths are listed in full under a heading for each length, and only as many as were asked
for: the fast solver leaves longer ones on its way to a short one. The list (`paths.rs`)
is written out again only when it changes, and only the lines in view are drawn.

**Solver settings** change speed and memory, not answers. Measured on a random state
(`bench_tables`, 16 threads):

| Choice | Memory | Effect |
|---|---|---|
| Fast solver off | −1.6 GB | no quick paths |
| Two-phase search off | −1.1 GB | paths about 1.6 twists longer after the first second |
| Optimal solver off | −1.1 GB | no lower bounds |
| Distance table of 0.5 GB | −0.5 GB | about half as fast |
| Distance table of 17 MB | −1.1 GB | about 30 times slower at ruling out 10 moves (0.25 s instead of 0.011), more beyond |
| Tables mapped, not copied | reclaimable by the OS | fast solver 4% slower; optimal up to a third slower (with the files cached) |

There are also thread counts for each solver and
the table folder. Tables load on first use (or at startup, by a setting),
one solver at a time, and are replaced when their settings change.

## Twists and rotations

Whole-puzzle rotations are shown in the hypercubing.xyz plane notation: `xy` turns +x
to +y (R to U), `xy2` is the half turn, and `yx` undoes `xy` (axes x R, y U, z F,
w O). A rotation not in one plane is written as the fewest plane rotations, such as
`xy zw` (`notation::format_rotation`). Input also accepts the older cell form.

**Camera turns are recorded as rotations.** In From's and To's views, once the
camera (its orbit, or Ctrl-click, which turns the 4D view so a cell is in the middle)
has turned nearer to another whole-puzzle orientation than the one recorded, counting
from the default camera, that rotation is recorded at the end and the camera is
turned back by it, so nothing on screen jumps. Until the next twist, further turns
amend that one rotation (still one undo), and turning back removes it. Turning
halfway about the puzzle's U-D axis and twisting the cell then on the right records `xz2 RU`. The twists
say what the user turned, as they saw it; solvers ignore rotations anyway.
Dragging turns the
puzzle about the screen's axes, any way up: it has no top, so there are no poles for the
camera to stop at. Double-click resets the camera, recording nothing. The paint view is different:
Ctrl-click there only changes the view, since a painting has no twists to record.

**The middle of a sequence.** Twisting the puzzle there drops the twists after the caret,
since the state they were for isn't reached any more; it is one edit, so undo brings them
back. Deleting twists or typing in the box edits the sequence as text and keeps the rest.
Turning the camera there records nothing, so looking around leaves the sequence as it
is. If a twist follows, the turn is recorded with it. (Recording the turn and its inverse
would also keep the rest right, but would leave both behind after every look.)

Stepping, jumping or undoing past a whole-puzzle rotation also straightens the camera: it
goes to the default view, or that turned by a whole-puzzle rotation if one is nearer.
Without that it would stay as far off as the drag that recorded the rotation ended.

## Implementation

- `problem.rs`: the ends and the problem. `search.rs`: searches and tables.
  `state.rs`: a session, which is a timeline that edits like text, with undo. Each end has one,
  and so does the shown path.
- `panels/`: `ends`, `results`, `paths`, `text` (typed boxes), `paint`, `timeline`, `facts`
  (Details), `settings`, `help`. `render/`: the puzzle and its gizmo.
- The problem and settings are saved between runs; results are not.
- **Screenshots:** `cargo test -p hypersolve-app screens -- --ignored` clicks through
  the main tasks with `egui_kittest` (wgpu, no window) and writes `target/screens/`.

## Not done

- **Several colors for one sticker** in a partial goal, such as "O or I", for orienting
  pieces. The solver takes any set of colors; painting them needs a design.
- **Limiting the moves allowed.** Filtering results is easy; searching that way needs
  tables for those moves.
- Importing Hyperspeedcube logs, and showing the distance at each step of a solve.
