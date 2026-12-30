# Hypersolve

A fast solver for the [2<sup>4</sup> Rubik's cube](https://hypercubing.xyz/puzzles/2x2x2x2/),
as a desktop app and a Rust library.

![The app, showing an 8-twist scramble solved in 6 twists](docs/images/app.png)

> **Status:** in development, and usable. This is a ground-up rewrite on the `rewrite`
> branch. Expect the library's API, the app's layout and the table files to change.
> The original command-line version is at the
> [`legacy-v1`](https://github.com/ajtaurence/Hypersolve/tree/legacy-v1) tag.

## What it does

- **Finds short solutions fast.** Random states average about 17.4 moves after one second
  and 17.0 after ten, on 16 threads.
- **Finds optimal solutions** and proves them, for states up to about 12 moves from
  solved. It can also list the next shortest ones.
- **Bounds the distance** of any state from both ends. For a random state that is
  usually something like 12 to 17: proving much more is out of reach.
- **Goes from any state to any other**, not only to solved. Shortening a sequence is
  one case of that.
- **Makes random-state scrambles** from a seed that anyone can check them against
  (library only for now).

Lengths are in the slice-turn metric (STM): any twist of one cell is one move, and
rotating the whole puzzle is free.

## Running the app

You need [Rust](https://www.rust-lang.org/tools/install) 1.95 or later.

```sh
git clone --branch rewrite https://github.com/ajtaurence/Hypersolve.git
cd Hypersolve
cargo run --release -p hypersolve-app
```

The first search builds the solvers' tables, which takes a minute or two, 4 GB of memory
and 2.7 GB of disk space. After that they load in a few seconds and use 2.6 GB of memory.
Settings → Search can trade speed for less memory.

It is developed on Linux. Windows and macOS should work but haven't been tried.

### Using it

Set **From** to the state you have and **To** to the state you want, then press
**Find paths**. Each is a solved, painted or random start, plus any twists after it.

| To | Do this |
|---|---|
| Solve a scramble | Type or paste it into From |
| Solve a puzzle in your hands | Choose Painted in From and copy its stickers |
| Solve only some pieces or colors | Choose Painted in To and paint what you want; blank stickers can be any color |
| Find an algorithm for a pattern | Choose Painted in From and leave blank what doesn't matter |
| Keep a pattern and change the rest | Paint the same in From and To, and ask for more than one path |
| Shorten a sequence | Type it into From and press Shorten |
| Get from one state to another | Set both From and To |
| Make a random-state scramble | Choose Random in To, with no twists after it, and find paths from solved |
| Check a scramble | Put its twists in From and only its seed in To: they should be the same state |

Help (F1) lists the mouse and keyboard controls. Twists can be written in
[standard notation](https://hypercubing.xyz/notation/) or MC4D's.

## Using the library

```rust,no_run
use hypersolve::{BuildOptions, Cube, TableStore, parse_sequence, to_moves};
use hypersolve::{FastOptions, FastSolver, FastTables, OptimalOptions, OptimalSolver, OptimalTables};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (moves, _rotation) = to_moves(parse_sequence("RU IF2 LB UO DF RB OU IR")?);
    let cube = Cube::SOLVED.apply_all(moves);

    // Tables are built and saved on first use, then loaded.
    let store = TableStore::default();

    // A short solution: one second on every core by default.
    let fast = FastSolver::new(FastTables::load(&store, BuildOptions::default()));
    let short = fast.solve(&cube, &FastOptions::default()).solution;

    // The three shortest solutions, and a proven lower bound if time runs out first.
    let optimal = OptimalSolver::new(OptimalTables::load(&store, BuildOptions::default()));
    let options = OptimalOptions {
        max_solutions: 3,
        time_limit: Some(std::time::Duration::from_secs(10)),
        ..OptimalOptions::default()
    };
    let result = optimal.solve(&cube, &options);
    println!("{short:?}\n{:?}\nat least {}", result.solutions, result.lower_bound);
    Ok(())
}
```

`BoundsSolver` runs both at once and reports each improvement, and `scramble` makes and
verifies scrambles. The crates aren't published yet, so use a git dependency, or
`cargo doc --open` in a clone to read the documentation.

Tables are kept in `$HYPERSOLVE_DATA_DIR`, or else the platform's data folder
(`~/.local/share/hypersolve` on Linux).

## How it works

The fast solver takes a state through a chain of three subgroups, then switches to a
longer search with two phases that ends in a large table, trying many symmetric versions
of the state at once. The optimal solver is an iterative-deepening search
that ends early in a table of every state within 6 moves of solved, where one lookup covers
all the twists of a cell. Both use AVX-512 when the CPU has it, SSSE3 when it
doesn't, and portable code elsewhere.

The [design notes](docs/design/README.md) have the details and measurements.

| Path | Contents |
|---|---|
| `crates/hypersolve-core` | Puzzle model, moves, notation, symmetry and SIMD kernels |
| `crates/hypersolve-tables` | Building, storing and loading tables |
| `crates/hypersolve` | The solvers and scrambles |
| `crates/hypersolve-app` | The desktop app |

## Goals

- **Partial goals**: several colors for one sticker, such as for orienting pieces, and
  shorter paths to goals far away.
- **Restricted moves**: search with only the twists you allow.
- **[Hyperspeedcube](https://hypercubing.xyz/software/hyperspeedcube/) logs**: import a
  solve, and see where it could have been shorter.
- **Better bounds** for random states, from above and below.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Tests that need the solvers' tables are ignored by default. Run them one at a time, since
each can load over 1 GB:

```sh
cargo test --release --workspace -- --ignored --test-threads=1
```

If building the app runs out of memory, limit the jobs, for example with `cargo build -j4`.

## License

[MIT](LICENSE)
