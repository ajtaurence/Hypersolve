# The desktop app (M8)

Status: design, with a prototype of the graph. It replaces the first layout (a side
panel of Puzzle / Tools / Settings tabs around one puzzle), which felt clunky because
every tool had a different idea of where its input came from.

## The idea

The app works with three kinds of value, **states**, **sequences** and
**symmetries**, and with operations between them: apply a sequence to a state, solve
a state, mirror either, combine symmetries, and so on. These form a dataflow graph, so the app *is* a node graph. You build
values from nodes, and every node's output updates when its inputs change.

The puzzle view is not the center of the app. Nodes have three roles:

- **Inputs you edit.** Only the nodes where you make a value by hand interact with
  the puzzle: selecting a **Sequence input** lets you twist the puzzle to edit its
  twists, and selecting a **Paint input** opens the paint editor.
- **Operations** compute, with settings in the right panel and nothing in the
  middle.
- **Displays** show their inputs in the middle: a **View** node shows a state, or a
  sequence played on one; an **Info** node shows everything known about a value.

Selecting any node puts its settings on the right; selecting an input, View or Info
node also puts it in the middle, where it stays while you select other nodes. The
viewed node is outlined in the graph and named in the toolbar, so several View nodes
are fine. (Docking several views side by side, with `egui_dock`, which supports egui
0.38, is a later step.)

## Values

### Sequences

A sequence is a list of **physical twists**, whole-puzzle rotations included (`Twist`
in `hypersolve-core`). It has no start state of its own.

Whole-puzzle rotations are shown in the hypercubing.xyz plane notation: `xy` turns +x
to +y (R to U), `xy2` is the half turn, and `yx` undoes `xy` (axes x R, y U, z F,
w O). A rotation not in one plane is written as the fewest plane rotations, such as
`xy zw` (`notation::format_rotation`). Input also accepts the older cell form.

**Camera turns are recorded as rotations.** In a Sequence input's view, once the
camera (its orbit, or Ctrl-click, which turns the 4D view so a cell is in the middle)
has turned nearer to another whole-puzzle orientation than the one recorded, counting
from the default camera, that rotation is recorded at the caret and the camera is
turned back by it, so nothing on screen jumps. Until the next twist, further turns
amend that one rotation (still one undo), and turning back removes it. Orbiting
halfway round and twisting the cell then on the right records `xz2 RU`. The twists
say what the user turned, as they saw it; solvers ignore rotations anyway.
Double-click resets the camera to the default view of the puzzle as it is, recording
nothing. The paint view is different: Ctrl-click there only changes the view, since
a painting has no twists to record.

Sequences produced by the app are always physical too. A Solve node turns the
solver's generators into twists in its input's frame (`Move::twist` conjugated by the
input's orientation), so that `Apply(A, Solve(A))` is solved exactly as drawn.

### States

A state is the puzzle as physically held: an `Oracle`, each piece's rotation from its
home. What counts as "the same state" depends on the question, so the app is
explicit about three levels:

| Level | Ignores | Model | Used for |
|---|---|---|---|
| **Physical** | nothing | `Oracle` | what the viewer draws; Apply, Paint |
| **Up to rotation** | turning the whole puzzle | `Cube` (normalized) | solvers, the state's index, the solved check |
| **Symmetry class** | recoloring: conjugating by any of the 384 symmetries; optionally inverting | the class representative | distance, order, stabilizer, cycle structure |

Every property belongs to the coarsest level it is invariant under, and the
Info node groups properties by level. That answers questions like "does mirroring
change this?" at a glance: a mirror changes the index but not the distance.

Colors are not part of a state. A state says where each piece is and how it is
turned, and colors are a display setting. (A *recolored* state is a different state
in the same symmetry class.)

### Symmetries

A symmetry is one of the 384 rotations and reflections of 4-space (`SignedPerm`),
picked by axis permutation and signs, with names for the common ones such as
"mirror R ↔ L". Symmetries are values like the others: they can be inverted,
combined (`then ∘ first`), and transformed by another symmetry (`s t s⁻¹`). The
Info node says whether one is a rotation or a reflection, its order, where each axis
goes, and a rotation's whole-puzzle twists in notation.

### Node settings

Anything a node takes that isn't wired (a sequence's twists, a Simplify node's
options, a Transform's default symmetry, later a seed or time limit) is a
**setting**, edited at the top of the right panel when the node is selected. Nodes
themselves stay small: a title, pins, and a one-line summary of each output.

## The graph

- Nodes have typed input and output sockets; a wire connects an output to an input
  of the same type. Cycles are refused.
- **Default inputs.** An unconnected input uses a default shown on the socket. A
  state input defaults to *solved*, so "a sequence on its own" is just Apply with its
  state input left empty: nothing is assumed silently. A Transform's symmetry input
  defaults to the symmetry in its settings.
- **Evaluation is lazy and cached.** A node recomputes when an input or its own
  parameters change, and only if something downstream (a View, an Info node, or
  a visible node preview) needs its output.
- **Slow nodes run in the background** (solvers, exact distance). Their outputs can
  be *pending* or *partial*: a Bounds node shows "12–15, still running" and narrows
  it; a Solve node shows its best solution so far. Each has a Stop button, and
  changing an input stops and restarts it. Downstream nodes use the partial output
  where it makes sense (Apply of a best-so-far solution) and say so.
- **Solver tables** are loaded once for the whole app, in the background, when the
  first node needing them runs, with per-table progress (`BuildOptions::on_table`).

## Node catalog

Inputs marked with a default can be left unconnected.

### Inputs

A node that makes a value from what you enter in it is an **input** node, named
"… input", with a tinted header. **Solved state** is the one input that takes no input
at all.

| Node | Inputs | Outputs | Selected view |
|---|---|---|---|
| **Sequence input** | view on (a state; optional) | sequence | the interactive puzzle: gizmo plus timeline, editing the twists |
| **Solved state** | — | state | none |
| **Paint input** | — | state | the paint editor: palette, live validation, errors pointing at stickers; Ctrl-click turns the view to reach the hidden cell |
| **Symmetry input** | — | symmetry | none (an Info node describes it) |
| **Scramble input** | — | state, sequence (seed in settings, or random) | the state, with its seed and whether its moves verify |

A Sequence input outputs only its twists, typed in its settings or made by twisting
its view. A state wired to its *view on* input only sets what the editor shows the
twists on; without one, a setting picks solved colors or plain gray (when only the
twists matter). To get the state twists reach, Apply them. Its timeline edits like text: a twist goes in at
the caret, Backspace and Delete remove twists, Ctrl+Z and Ctrl+Shift+Z undo and redo
edits. The caret only sets which state is shown; the node outputs every twist.

### Operations

| Node | Inputs | Output | Selected view |
|---|---|---|---|
| **Apply** | state (solved), sequence | state | the sequence playing on the input, with the timeline |
| **Invert** | state, sequence *or* symmetry | same type | the output |
| **Transform** | state, sequence or symmetry; symmetry (its setting) | same type | conjugation by a symmetry: mirrors, rotations, recoloring |
| **Combine** | symmetries first, then | symmetry | none |

### Displays

| Node | Inputs | Shows in the middle |
|---|---|---|
| **View** | state (solved, or gray by a setting), sequence (none) | the state, or the sequence playing on it with the timeline (none for a state alone) |
| **Info** | any value | everything known about it (below) |
| **Simplify** | sequence; options: canonical or merged, keep the final rotation | sequence | the output playing from solved |
| **Concatenate** | sequence, sequence | sequence | — |
| **Commutator / conjugate** | sequences A, B | `A B A' B'` / `A B A'` | — |

### Solvers

| Node | Inputs | Output | Selected view |
|---|---|---|---|
| **Solve** | state; settings: fast or optimal (count), time limit | sequence: the picked solution, else the shortest | settings show progress, the solutions as they arrive, Stop and Solve again |
| **Path** | states A, B | sequence | as Solve, for `A⁻¹B`: twists from A to B (up to a rotation, optionally ending with it) |
| **Bounds** | state | distance interval | the interval narrowing over time |

### Output

| Node | Inputs | What it does |
|---|---|---|
| **Export** | sequence | text in Standard or MC4D notation, to copy; later, files |

The Info node is the one place facts are shown, so nodes stay small.

## The window

```
┌────────────────────────────────────────────┬──────────────────┐
│                                            │                  │
│   main view: the viewed input's editor,    │   settings of    │
│   or a View or Info node's display         │   the selected   │
│   (puzzle, paint, facts, solver results)   │   node, and View │
│                                            │   / Info buttons │
│   [timeline bar when a sequence plays]     │                  │
├────────────────────────────────────────────┴──────────────────┤
│   node graph (resizable; can be maximized)                    │
└───────────────────────────────────────────────────────────────┘
```

Settings and Help stay where they are: a settings window or tab, and the Help
window. The graph and the view can swap sizes, since building a graph and looking at
a puzzle want the space at different times.

## Info

**Every state**, by level:

- *Physical:* orientation (the rotation that would normalize it), whether solved
  exactly.
- *Up to rotation:* solved or not, index (`Cube::index`), permutation parity,
  pieces in place, pieces in place and oriented.
- *Symmetry class:* distance (bounds, or exact when an optimal solve or the ball
  tables have it), order, stabilizer (which symmetries fix it, so how symmetric it
  is) and orbit size (`orbit_size`), whether it is equivalent to its inverse, cycle
  structure of the pieces and orientations, each table's lower bound.

**Every sequence:** length in twists (and how many are rotations), length in solver
moves (STM) after simplifying, the rotation it leaves, its order, and the state it
reaches from solved (with that state's properties a click away).

Properties that need tables or a search say so and compute on demand.

## Workflows to check the design against

1. **Scramble and solve.** Scramble input → Solve. Select Solve to watch solutions stream
   in and preview the best; Apply(Scramble input, Solve) shows it solved.
2. **From one state to another.** Two Sequence input (or Paint input) nodes → Path. Select Path to
   see the sequence; an Info node gives its length.
3. **Look at a painted state.** Paint input → Info: it shows its distance
   bounds, order and symmetry; Solve finds a solution.
4. **Mirror an algorithm.** Sequence input → Transform (mirror R ↔ L) → Export. Select
   Transform to compare before and after.
5. **Is this state symmetric?** Any state → Info: its stabilizer.
6. **Replay a solve log** (later): an HSC2 log import adds a Scramble-like input and
   a Sequence for each solve in the file.

## Persistence

A **workspace** (the graph: nodes, wires, parameters, painted and twisted states,
layout) saves to a file, and the last one reopens on start. Settings stay in eframe
storage. Solver results are not saved; they are recomputed.

## Implementation

- **Graph crate:** `egui-snarl` (actively maintained; the other egui node-graph
  crates are abandoned or several egui versions behind). Snarl 0.13 targets egui
  0.37 while the app uses 0.38, so until it catches up we build it with egui 0.38
  patched in.
- **Model:** a `Node` enum (one variant per node kind, with its settings and any
  owned data such as a Sequence input's twists) and a `Value` enum (`State`,
  `Sequence`, `Symmetry`, later `Seed`, …). Evaluation walks the graph from the outputs that are needed,
  caching each node's output with its inputs' versions.
- **Library additions:** `Oracle::inverse` and `Oracle::conjugate` (states at the
  physical level), state order and stabilizer helpers, and `Oracle::from_stickers` and
  `stickers::deduce` for Paint input (done).
- **What carries over:** the renderer and gizmo (the Sequence input's editor and every
  state view), the timeline bar (Apply and Sequence input), the sequence transforms
  (Invert, Transform, Simplify, Export), the scramble verifier (Scramble's view) and
  the Help window.

- **Screenshots:** `cargo test -p hypersolve-app screens -- --ignored` renders the
  whole window in several states with `egui_kittest` (wgpu, no window) into
  `target/screens/`, to check the layout without clicking through the app.
- **Nodes stay small:** no value summaries on pins, and labels only where color
  doesn't tell inputs apart (Combine's first and then, a Sequence input's view on).
  Errors show as ⚠ with the reason on hover; a running Solve shows a spinner.

### Stages

1. Prototype (done): input nodes, Apply and Invert, with the selected node shown in
   the main view. Tests the crate and the click-to-view idea.
2. The inspector, and Transform and Simplify nodes (done; the inspector grows with each stage).
   Then (done) one Sequence input in place of State input, Sequence input and
   Twist; text-like timeline editing with undo; settings in the right panel;
   symmetries as values, with Symmetry input and Combine. Then (done) Sequence input
   outputs only twists, with Solved state, View and Info nodes for the rest.
3. Background evaluation, tables, and Solve, Path, Bounds and Scramble. Solve is
   done: `solver.rs` runs each Solve node's search on its own thread, keyed by the
   input state (up to rotation) and the settings, so changing either restarts it;
   evaluation reads what it has found so far. Tables load once, on first use.
4. Paint input (done): `Oracle::from_stickers` with errors naming the pieces, and
   `stickers::deduce`, which fills in forced colors live (under 5 ms on real
   paintings) by searching for states that match.
5. Workspace files, HSC2 log import, polish.

## Open questions

- Whether nodes show a small live preview of their state on the node itself (nice,
  but dozens of puzzle renders per frame).
- A Solve node with several solutions has one output with a picker (in its
  settings). Whether a node should also offer them as a list value is open.
