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

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hypersolve_core::kernels::{self, Kernel, WithKernel};
use hypersolve_core::moves::TWISTS_PER_FACE;
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::{Cube, Move, N_MOVES};
use hypersolve_tables::cell_filter::CellFilter;
use hypersolve_tables::class_ball::ClassBall;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;

use crate::stop::{Stop, StopOnPanic};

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
    /// shortest.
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
    all: Box<[Move]>,
    lists: MoveLists,
    /// Over `all`, whose positions are the move indices.
    filter: &'static SequenceFilter,
}

/// The moves allowed after a move on each cell (0..3 = I, R, U, F; 4 = none), with
/// their state permutations contiguous for batched application.
#[derive(Debug)]
struct MoveLists {
    moves: [Box<[Move]>; 5],
    cubes: [Box<[Cube]>; 5],
}

impl MoveLists {
    fn new() -> MoveLists {
        let moves: [Box<[Move]>; 5] =
            std::array::from_fn(|last| Move::all().filter(|&m| face_of(m) != last).collect());
        let cubes = std::array::from_fn(|i| moves[i].iter().map(|m| *m.cube()).collect());
        MoveLists { moves, cubes }
    }
}

#[derive(Clone, Copy)]
struct Views<'a> {
    ball: &'a ClassBall,
    cells: &'a CellFilter,
}

struct Shared<'a> {
    stop: AtomicBool,
    /// Stopped by the time limit or from outside: the current iteration is
    /// incomplete.
    timed_out: AtomicBool,
    deadline: Option<Instant>,
    /// Set by another solver to stop this one.
    external_stop: Option<&'a AtomicBool>,
    /// Set by the caller ([`OptimalOptions::stop`]).
    user_stop: Option<&'a AtomicBool>,
    wanted: usize,
    found: Mutex<Vec<Vec<Move>>>,
    #[allow(clippy::type_complexity)]
    on_solution: Mutex<&'a mut (dyn FnMut(&[Move]) + Send)>,
}

/// A subtree root of an iteration, and the moves to it.
#[derive(Clone)]
struct Prefix {
    state: Cube,
    path: Vec<Move>,
}

#[inline(always)]
fn face_of(m: Move) -> usize {
    m.index() / 23
}

/// The moves (bits by index) `filter` allows after `path`.
#[inline(always)]
fn allowed_after(filter: &SequenceFilter, path: &[Move]) -> u128 {
    let at = |back: usize| {
        path.len()
            .checked_sub(back)
            .map_or(filter.none(), |i| path[i].index())
    };
    filter.after(at(2), at(1))
}

/// The moves (bits by index) on each axis.
fn moves_by_axis() -> [u128; 4] {
    let mut axes = [0; 4];
    for m in Move::all() {
        axes[m.axis()] |= 1 << m.index();
    }
    axes
}

struct Worker<'a, 's, K> {
    k: K,
    v: Views<'a>,
    all: &'a [Move],
    lists: &'a MoveLists,
    filter: &'a SequenceFilter,
    /// The moves (bits by index) on each axis.
    axes: [u128; 4],
    shared: &'a Shared<'s>,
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
            let s = self.shared;
            if s.deadline.is_some_and(|d| Instant::now() >= d)
                || s.external_stop.is_some_and(|x| x.load(Ordering::Relaxed))
                || s.user_stop.is_some_and(|x| x.load(Ordering::Relaxed))
            {
                s.timed_out.store(true, Ordering::Relaxed);
                s.stop.store(true, Ordering::Relaxed);
            }
            self.stopped = s.stop.load(Ordering::Relaxed);
        }
        self.stopped
    }

    fn last_face(&self) -> usize {
        self.path.last().map_or(usize::MAX, |&m| face_of(m))
    }

    /// The moves (bits by index) the sequence filter allows next.
    #[inline(always)]
    fn allowed(&self) -> u128 {
        allowed_after(self.filter, &self.path)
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
        if left <= self.v.ball.radius() {
            if self.v.ball.get(c).is_some_and(|d| d <= left) {
                self.tails(c, left);
            }
            return;
        }
        let radius = self.v.cells.radius();
        if left == radius + 1 {
            let last = self.path.last().map(|m| m.axis());
            for (axis, key) in c.cell_hashes([0, 1, 2, 3]).into_iter().enumerate() {
                if Some(axis) != last && self.v.cells.contains(key) && !self.stopped {
                    self.cell(c, axis, left - 1);
                }
            }
            return;
        }
        // All children at once.
        let k = self.k;
        let lists = self.lists;
        let slot = self.last_face().min(4);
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
            self.cells(moves, &children, &keep[..kept], left - 1);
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
    fn cells(&mut self, moves: &[Move], children: &[Cube; N_MOVES], keep: &[u8], left: u8) {
        let cells = self.v.cells;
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
        let cells = self.v.cells;
        let mut moves = self.allowed() & self.axes[axis];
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
                self.path.push(self.all[usize::from(*i)]);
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
        for i in 0..self.all.len() {
            let m = self.all[i];
            if allowed >> m.index() & 1 == 0 {
                continue;
            }
            let child = self.k.apply(c, m);
            if self.v.ball.get(&child).is_some_and(|d| d < left) {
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
        let s = self.shared;
        let mut found = s.found.lock().unwrap();
        if found.len() < s.wanted {
            found.push(self.path.clone());
            (s.on_solution.lock().unwrap())(&self.path);
        }
        if found.len() >= s.wanted {
            s.stop.store(true, Ordering::Relaxed);
            self.stopped = true;
        }
    }
}

struct Job<'a, 's> {
    v: Views<'a>,
    all: &'a [Move],
    lists: &'a MoveLists,
    filter: &'a SequenceFilter,
    shared: &'a Shared<'s>,
    original: Cube,
    prefixes: &'a [Prefix],
    next: &'a AtomicUsize,
    left: u8,
}

impl WithKernel for Job<'_, '_> {
    type Output = u64;

    fn run<K: Kernel>(self, k: K) -> u64 {
        let mut w = Worker {
            k,
            v: self.v,
            all: self.all,
            lists: self.lists,
            filter: self.filter,
            axes: moves_by_axis(),
            shared: self.shared,
            original: self.original,
            path: Vec::with_capacity(64),
            nodes: 0,
            next_check: 0,
            stopped: false,
        };
        while let Some(p) = self.prefixes.get(self.next.fetch_add(1, Ordering::Relaxed)) {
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
            all: Move::all().collect(),
            lists: MoveLists::new(),
            filter: SequenceFilter::all(),
        }
    }

    pub fn tables(&self) -> &OptimalTables {
        &self.tables
    }

    fn views(&self) -> Views<'_> {
        Views {
            ball: &self.tables.ball,
            cells: &self.tables.cells,
        }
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

    /// [`OptimalSolver::solve_with`], also stopping when `stop` is set or when
    /// `on_lower` returns true. `on_lower(d)` is called before searching depth `d`:
    /// `d` is then a proven lower bound.
    pub(crate) fn run(
        &self,
        cube: &Cube,
        options: &OptimalOptions,
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
        on_lower: &mut dyn FnMut(usize) -> bool,
        external_stop: Option<&AtomicBool>,
    ) -> OptimalResult {
        let start = Instant::now();
        let shared = Shared {
            stop: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
            deadline: options.time_limit.and_then(|d| start.checked_add(d)),
            external_stop,
            user_stop: options.stop.as_ref().map(Stop::flag),
            wanted: options.max_solutions.max(1),
            found: Mutex::new(Vec::new()),
            on_solution: Mutex::new(on_solution),
        };
        let v = self.views();
        let max_length = options.max_length.unwrap_or(64).min(64) as u8;
        let mut lower = self.lower_bound(cube) as u8;
        let mut nodes = 0;
        let mut d = lower;
        while d <= max_length {
            // With no solution yet, every shorter length has been ruled out.
            if shared.found.lock().unwrap().is_empty() && on_lower(usize::from(d)) {
                shared.timed_out.store(true, Ordering::Relaxed);
                break;
            }
            let before = shared.found.lock().unwrap().len();
            nodes += self.iteration(cube, d, options.threads.max(1), v, &shared);
            let found = shared.found.lock().unwrap().len();
            if shared.timed_out.load(Ordering::Relaxed) || found >= shared.wanted {
                break;
            }
            if found == before && found == 0 {
                lower = d + 1;
            }
            d += 1;
        }
        let solutions = shared.found.into_inner().unwrap();
        let finished = !shared.timed_out.load(Ordering::Relaxed);
        OptimalResult {
            lower_bound: solutions.first().map_or(usize::from(lower), Vec::len),
            solutions,
            finished,
            nodes,
            elapsed: start.elapsed(),
        }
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
    /// shorter ones, until one of `stops` is set or the `deadline` passes. Returns the number
    /// of nodes.
    pub(crate) fn of_length(
        &self,
        cube: &Cube,
        d: usize,
        threads: usize,
        deadline: Option<Instant>,
        stops: [Option<&AtomicBool>; 2],
        on_solution: &mut (dyn FnMut(&[Move]) + Send),
    ) -> u64 {
        if self.lower_bound(cube) > d {
            return 0;
        }
        let shared = Shared {
            stop: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
            deadline,
            external_stop: stops[0],
            user_stop: stops[1],
            wanted: usize::MAX,
            found: Mutex::new(Vec::new()),
            on_solution: Mutex::new(on_solution),
        };
        self.iteration(cube, d as u8, threads, self.views(), &shared)
    }

    /// One IDA* iteration: every solution of exactly `d` moves, split over threads by
    /// the first moves.
    fn iteration(
        &self,
        cube: &Cube,
        d: u8,
        threads: usize,
        v: Views<'_>,
        shared: &Shared<'_>,
    ) -> u64 {
        let r = v.cells.radius();
        // Subtree roots two moves deep (about 6,000), or fewer near the ball.
        let depth = d.saturating_sub(r).min(2);
        let mut prefixes = vec![Prefix {
            state: *cube,
            path: Vec::new(),
        }];
        for _ in 0..depth {
            let mut next = Vec::new();
            for p in &prefixes {
                let allowed = allowed_after(self.filter, &p.path);
                for &m in &self.all {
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
        let next = AtomicUsize::new(0);
        let threads = threads.min(prefixes.len()).max(1);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    let job = Job {
                        v,
                        all: &self.all,
                        lists: &self.lists,
                        filter: self.filter,
                        shared,
                        original: *cube,
                        prefixes: &prefixes,
                        next: &next,
                        left: d - depth,
                    };
                    scope.spawn(move || {
                        let _guard = StopOnPanic(&shared.stop);
                        kernels::dispatch(job)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("optimal worker panicked"))
                .sum()
        })
    }
}
