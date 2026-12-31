//! Optimal and n-shortest solutions, and proven lower bounds.
//!
//! Depth-first search over all 92 moves, one length after another. It stops short of the
//! end: with one move more left than a [`CellFilter`]'s radius, one probe for each cell
//! tells whether any of its twists may lead within the radius. What passes is checked
//! against the filter in other ways, and then solutions are completed by walking down
//! the distances of a [`ClassBall`].
//!
//! Iteration `d` finds the move sequences of exactly `d` moves that solve the state and
//! that a [`SequenceFilter`] allows. Those it leaves out equal another one through a change
//! to at most three consecutive moves, such as swapping two that commute.
//! The first iteration with a solution gives optimal solutions; later ones give the
//! next shortest. An iteration that completes without a solution proves that the
//! distance exceeds `d`.
//!
//! Reach on this hardware: see docs/design/optimal.md.

use std::time::Duration;

use hypersolve_core::kernels::{self, Kernel, WithKernel};
use hypersolve_core::moves::TWISTS_PER_FACE;
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Move, N_MOVES};
use hypersolve_tables::cell_filter::CellFilter;
use hypersolve_tables::class_ball::ClassBall;
use hypersolve_tables::parallel::{Chunks, share};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

use crate::deepen::{Found, MAX_LENGTH, OnSolution, deepen};
use crate::stop::{Halt, Stop, StopOnPanic};

/// How far from solved the search looks states up, and the memory for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DistanceTable {
    /// Radius 5, 17 MB.
    Small,
    /// Radius 6, 0.55 GB.
    Medium,
    /// Radius 6, 1.1 GB: fewer false hits to check than [`DistanceTable::Medium`].
    #[default]
    Large,
}

impl DistanceTable {
    pub const ALL: [DistanceTable; 3] = [
        DistanceTable::Small,
        DistanceTable::Medium,
        DistanceTable::Large,
    ];

    /// The filter's radius. The class ball's is one less.
    pub const fn radius(self) -> u8 {
        match self {
            DistanceTable::Small => 5,
            DistanceTable::Medium | DistanceTable::Large => 6,
        }
    }

    const fn filter_bytes(self) -> usize {
        match self {
            DistanceTable::Small => 1 << 24,
            DistanceTable::Medium => 1 << 29,
            DistanceTable::Large => 1 << 30,
        }
    }

    /// Bytes of the filter and the class ball.
    pub fn bytes(self) -> usize {
        self.filter_bytes() + ClassBall::bytes_for(self.radius() - 1)
    }
}

/// Which tables to load, trading memory for speed. The results are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptimalConfig {
    pub table: DistanceTable,
    /// Copy the tables into memory (in huge pages, which are faster to probe).
    /// Otherwise they stay mapped from disk, in memory the OS can take back.
    pub resident: bool,
}

impl Default for OptimalConfig {
    fn default() -> Self {
        OptimalConfig {
            table: DistanceTable::default(),
            resident: true,
        }
    }
}

/// Tables for optimal search.
#[derive(Debug)]
pub struct OptimalTables {
    /// Every symmetry class within one move less than the filter's radius.
    pub ball: ClassBall,
    /// Every state within a radius ([`OptimalConfig::table`]), looked up by cell.
    pub cells: CellFilter,
}

impl OptimalTables {
    /// Loads the tables from `store`, building and saving any that are missing.
    pub fn load(store: &TableStore, options: BuildOptions<'_>) -> OptimalTables {
        OptimalTables::load_with(store, options, OptimalConfig::default())
    }

    /// Like [`OptimalTables::load`], with a choice of tables.
    pub fn load_with(
        store: &TableStore,
        options: BuildOptions<'_>,
        config: OptimalConfig,
    ) -> OptimalTables {
        let radius = config.table.radius();
        let mut t = OptimalTables {
            ball: store.class_ball("stm", radius - 1, options),
            cells: store.cell_filter(radius, config.table.filter_bytes(), options),
        };
        // Every table is probed at random; huge pages avoid a TLB miss per probe.
        if config.resident {
            t.ball.make_resident();
            t.cells.make_resident();
        }
        t
    }

    /// Bytes of table data in memory.
    pub fn bytes(&self) -> usize {
        self.ball.bytes() + self.cells.bytes()
    }
}

/// The axes ([`Move::axis`]) besides each one.
const OTHER_AXES: [[usize; 3]; 4] = [[1, 2, 3], [0, 2, 3], [0, 1, 3], [0, 1, 2]];

/// What to search for and when to stop.
#[derive(Clone, Debug)]
pub struct OptimalOptions {
    pub threads: usize,
    /// Stop after this many solutions: 1 for an optimal solution, n for the n
    /// shortest. 0 counts as 1.
    pub max_solutions: usize,
    /// Do not search for solutions longer than this.
    pub max_length: Option<usize>,
    pub time_limit: Option<Duration>,
    /// Stops the search when set, as if out of time.
    pub stop: Option<Stop>,
}

impl Default for OptimalOptions {
    fn default() -> Self {
        OptimalOptions {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            max_solutions: 1,
            max_length: None,
            time_limit: None,
            stop: None,
        }
    }
}

/// Result of an optimal search.
#[derive(Clone, Debug)]
pub struct OptimalResult {
    /// Solutions in order of length: the shortest ones, as many as requested.
    pub solutions: Vec<Vec<Move>>,
    /// The state's distance is at least this (exact when `solutions` is non-empty).
    pub lower_bound: usize,
    /// Whether the search finished within its limits rather than running out of
    /// time: then `solutions` are the shortest. If there are fewer than requested, there
    /// are no others of at most `max_length`, except by changing at most three consecutive
    /// moves of a sequence to others that do the same.
    pub finished: bool,
    pub nodes: u64,
    pub elapsed: Duration,
}

/// Optimal solver over the 92 moves.
#[derive(Debug)]
pub struct OptimalSolver {
    tables: OptimalTables,
    lists: MoveLists,
    /// Over all moves, whose positions are the move indices.
    filter: &'static SequenceFilter,
}

#[derive(Debug)]
struct MoveLists {
    all: Box<[Move]>,
    /// The moves (bits by index) on each axis.
    axes: [u128; 4],
    /// The moves allowed after a move on each axis (4 = none), with their state
    /// permutations contiguous for batched application.
    moves: [Box<[Move]>; 5],
    cubes: [Box<[Cube]>; 5],
}

impl MoveLists {
    fn new() -> MoveLists {
        let moves: [Box<[Move]>; 5] =
            std::array::from_fn(|last| Move::all().filter(|m| m.axis() != last).collect());
        let cubes = std::array::from_fn(|i| moves[i].iter().map(|m| *m.cube()).collect());
        let mut axes = [0; 4];
        for m in Move::all() {
            axes[m.axis()] |= 1 << m.index();
        }
        MoveLists {
            all: Move::all().collect(),
            axes,
            moves,
            cubes,
        }
    }
}

/// A subtree root of an iteration, and the moves to it.
#[derive(Clone)]
struct Prefix {
    state: Cube,
    path: Vec<Move>,
}

struct Worker<'a, 's, K> {
    k: K,
    ball: &'a ClassBall,
    cells: &'a CellFilter,
    lists: &'a MoveLists,
    filter: &'a SequenceFilter,
    found: &'a Found<'s>,
    original: Cube,
    path: Vec<Move>,
    nodes: u64,
    /// Node count at which to next check the clock and the stop flag.
    next_check: u64,
    stopped: bool,
}

impl<K: Kernel> Worker<'_, '_, K> {
    fn should_stop(&mut self) -> bool {
        if self.stopped {
            return true;
        }
        if self.nodes >= self.next_check {
            self.next_check = self.nodes + 4096;
            self.stopped = self.found.halt.check();
        }
        self.stopped
    }

    /// The moves (bits by index) the sequence filter allows next.
    #[inline(always)]
    fn allowed(&self) -> u128 {
        self.filter.after_path(&self.path)
    }

    fn search(&mut self, c: &Cube, left: u8) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.search_body(c, left),
        )
    }

    #[inline(always)]
    fn search_body(&mut self, c: &Cube, left: u8) {
        self.nodes += 1;
        if self.should_stop() {
            return;
        }
        if left <= self.ball.radius() {
            if self.ball.get(c).is_some_and(|d| d <= left) {
                self.tails(c, left);
            }
            return;
        }
        let radius = self.cells.radius();
        if left == radius + 1 {
            let last = self.path.last().map(|m| m.axis());
            for (axis, key) in c.cell_hashes([0, 1, 2, 3]).into_iter().enumerate() {
                if Some(axis) != last && self.cells.contains(key) && !self.stopped {
                    self.cell(c, axis, left - 1);
                }
            }
            return;
        }
        // All children at once.
        let k = self.k;
        let lists = self.lists;
        let slot = self.path.last().map_or(4, |m| m.axis());
        let (moves, cubes) = (&lists.moves[slot], &lists.cubes[slot]);
        let mut children = [Cube::SOLVED; N_MOVES];
        k.then_batch(c, cubes, &mut children[..moves.len()]);
        let allowed = self.allowed();
        let mut keep = [0u8; N_MOVES];
        let mut kept = 0;
        for (i, m) in moves.iter().enumerate() {
            keep[kept] = i as u8;
            kept += (allowed >> m.index() & 1) as usize;
        }
        if left == radius + 2 {
            self.probe_cells(moves, &children, &keep[..kept], left - 1);
            return;
        }
        for &i in &keep[..kept] {
            let i = usize::from(i);
            self.path.push(moves[i]);
            self.search(&children[i], left - 1);
            self.path.pop();
            if self.stopped {
                return;
            }
        }
    }

    /// Children with `left` moves left, one more than the filter's radius: one probe for
    /// each cell that can be twisted next tells whether any of its twists may lead within
    /// it.
    #[inline(always)]
    fn probe_cells(&mut self, moves: &[Move], children: &[Cube; N_MOVES], keep: &[u8], left: u8) {
        let cells = self.cells;
        let mut keys = [[0u64; 3]; N_MOVES];
        let axes = |i: u8| OTHER_AXES[moves[usize::from(i)].axis()];
        for (&i, keys) in keep.iter().zip(&mut keys) {
            *keys = children[usize::from(i)].cell_hashes(axes(i));
            for &key in keys.iter() {
                cells.prefetch(key);
            }
        }
        self.nodes += keep.len() as u64;
        for (&i, keys) in keep.iter().zip(&keys) {
            for (axis, &key) in axes(i).into_iter().zip(keys) {
                if cells.contains(key) {
                    self.path.push(moves[usize::from(i)]);
                    self.cell(&children[usize::from(i)], axis, left - 1);
                    self.path.pop();
                    if self.should_stop() {
                        return;
                    }
                }
            }
        }
    }

    /// Searches on from the twists of one cell, with `left` moves left after them, the
    /// filter's radius. A state within it is in the filter for every axis, and so is its
    /// inverse.
    #[inline(always)]
    fn cell(&mut self, c: &Cube, axis: usize, left: u8) {
        let k = self.k;
        let cells = self.cells;
        let mut moves = self.allowed() & self.lists.axes[axis];
        let [first, others @ ..] = OTHER_AXES[axis];
        let mut twisted = [(0u8, Cube::SOLVED, 0u64); TWISTS_PER_FACE];
        let mut n = 0;
        while moves != 0 {
            let i = moves.trailing_zeros();
            moves &= moves - 1;
            let y = k.then(c, &Move::cubes()[i as usize]);
            let key = y.cell_hash(first);
            cells.prefetch(key);
            twisted[n] = (i as u8, y, key);
            n += 1;
        }
        self.nodes += n as u64;
        for (i, y, key) in &twisted[..n] {
            let holds = |key: &u64| cells.contains(*key);
            if holds(key)
                && y.cell_hashes(others).iter().all(holds)
                && y.inverse().cell_hashes([0, 1, 2, 3]).iter().all(holds)
            {
                self.path.push(self.lists.all[usize::from(*i)]);
                self.tails(y, left);
                self.path.pop();
                if self.stopped {
                    return;
                }
            }
        }
    }

    /// Every way to finish in exactly `left` moves from `c`, which the ball puts at
    /// distance at most `left`. The ball can rarely place a state too close (a tag
    /// collision), so the end is checked rather than trusted.
    fn tails(&mut self, c: &Cube, left: u8) {
        // Near solved the whole search happens here, so it must watch the clock too.
        self.nodes += 1;
        if self.should_stop() {
            return;
        }
        if left == 0 {
            if c.is_solved() {
                self.report();
            }
            return;
        }
        let allowed = self.allowed();
        for &m in &self.lists.all {
            if allowed >> m.index() & 1 == 0 {
                continue;
            }
            let child = self.k.apply(c, m);
            if self.ball.get(&child).is_some_and(|d| d < left) {
                self.path.push(m);
                self.tails(&child, left - 1);
                self.path.pop();
                if self.stopped {
                    return;
                }
            }
        }
    }

    fn report(&mut self) {
        assert!(
            self.original
                .apply_all(self.path.iter().copied())
                .is_solved(),
            "optimal solver produced a wrong solution"
        );
        self.found.add(&self.path);
        self.stopped = self.found.halt.is_stopped();
    }
}

struct Job<'a, 's> {
    solver: &'a OptimalSolver,
    found: &'a Found<'s>,
    original: Cube,
    prefixes: &'a [Prefix],
    chunks: Chunks<'a>,
    left: u8,
}

impl WithKernel for Job<'_, '_> {
    type Output = u64;

    fn run<K: Kernel>(self, k: K) -> u64 {
        let mut w = Worker {
            k,
            ball: &self.solver.tables.ball,
            cells: &self.solver.tables.cells,
            lists: &self.solver.lists,
            filter: self.solver.filter,
            found: self.found,
            original: self.original,
            path: Vec::with_capacity(64),
            nodes: 0,
            next_check: 0,
            stopped: false,
        };
        for p in self.chunks.flat_map(|r| &self.prefixes[r]) {
            w.path.clear();
            w.path.extend_from_slice(&p.path);
            w.search(&p.state, self.left);
            if w.stopped {
                break;
            }
        }
        w.nodes
    }
}

impl OptimalSolver {
    pub fn new(tables: OptimalTables) -> OptimalSolver {
        // What the filter lets through is looked up in the ball, one move on.
        assert!(
            tables.ball.radius() + 1 >= tables.cells.radius(),
            "the class ball's radius must be at least the filter's minus one"
        );
        OptimalSolver {
            tables,
            lists: MoveLists::new(),
            filter: SequenceFilter::all(),
        }
    }

    pub fn tables(&self) -> &OptimalTables {
        &self.tables
    }

    /// A lower bound on the distance from one lookup: exact near solved.
    pub fn lower_bound(&self, c: &Cube) -> usize {
        let ball = &self.tables.ball;
        usize::from(ball.get(c).unwrap_or(ball.radius() + 1))
    }

    /// Searches for the shortest solutions of `cube`.
    pub fn solve(&self, cube: &Cube, options: &OptimalOptions) -> OptimalResult {
        self.solve_with(cube, options, &mut |_| {})
    }

    /// Like [`OptimalSolver::solve`], calling `on_solution` with each solution as it is
    /// found (in order of length).
    pub fn solve_with(
        &self,
        cube: &Cube,
        options: &OptimalOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
    ) -> OptimalResult {
        self.run(cube, options, on_solution, &mut |_| false, None)
    }

    /// Like [`OptimalSolver::solve_with`], also calling `on_depth(d)` before searching
    /// depth `d`: `d` is then a proven lower bound, so a caller can show progress.
    pub fn solve_with_progress(
        &self,
        cube: &Cube,
        options: &OptimalOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
        on_depth: &mut dyn FnMut(usize),
    ) -> OptimalResult {
        self.run(
            cube,
            options,
            on_solution,
            &mut |d| {
                on_depth(d);
                false
            },
            None,
        )
    }

    /// [`OptimalSolver::solve_with`], also stopping with `outer` or when `on_lower` returns
    /// true. `on_lower(d)` is called before searching depth `d`: `d` is then a proven lower
    /// bound.
    pub(crate) fn run(
        &self,
        cube: &Cube,
        options: &OptimalOptions,
        on_solution: OnSolution<'_>,
        on_lower: &mut dyn FnMut(usize) -> bool,
        outer: Option<&Halt<'_>>,
    ) -> OptimalResult {
        let lengths = self.lower_bound(cube)..=MAX_LENGTH;
        deepen(
            lengths,
            options,
            outer,
            on_solution,
            on_lower,
            |d, found| self.iteration(cube, d, options.threads, found),
        )
    }

    /// About how many nodes it takes to search length `d` of one state with a filter of this
    /// radius.
    pub(crate) fn cost(radius: u8, d: usize) -> f64 {
        // Two moves are always made, and each way on takes the three hashes of the other
        // cells. Past the reach of the filter, every further move is one of about 61.
        let past = d as f64 - f64::from(radius) - 1.0;
        4e5 + 2.2 * 61f64.powf(past)
    }

    /// Calls `on_solution` with every solution of exactly `d` moves, whether or not there are
    /// shorter ones, until `halt` says to stop. Returns the number of nodes.
    pub(crate) fn of_length(
        &self,
        cube: &Cube,
        d: usize,
        threads: usize,
        halt: &Halt<'_>,
        on_solution: OnSolution<'_>,
    ) -> u64 {
        if self.lower_bound(cube) > d {
            return 0;
        }
        let found = Found::new(halt.within(None), usize::MAX, on_solution);
        self.iteration(cube, d, threads, &found)
    }

    /// One IDA* iteration: every solution of exactly `d` moves, split over threads by
    /// the first moves.
    fn iteration(&self, cube: &Cube, d: usize, threads: usize, found: &Found<'_>) -> u64 {
        let d = d as u8;
        let r = self.tables.cells.radius();
        // Subtree roots two moves deep (about 6,000), or fewer near the ball.
        let depth = d.saturating_sub(r).min(2);
        let mut prefixes = vec![Prefix {
            state: *cube,
            path: Vec::new(),
        }];
        for _ in 0..depth {
            let mut next = Vec::new();
            for p in &prefixes {
                let allowed = self.filter.after_path(&p.path);
                for &m in &self.lists.all {
                    if allowed >> m.index() & 1 == 0 {
                        continue;
                    }
                    let state = p.state.apply(m);
                    let mut path = p.path.clone();
                    path.push(m);
                    next.push(Prefix { state, path });
                }
            }
            prefixes = next;
        }
        let nodes = share(prefixes.len(), 1, threads, |chunks| {
            let _guard = StopOnPanic(&found.halt.stop);
            kernels::dispatch(Job {
                solver: self,
                found,
                original: *cube,
                prefixes: &prefixes,
                chunks,
                left: d - depth,
            })
        });
        nodes.into_iter().sum()
    }
}
