//! Optimal and n-shortest solutions, and proven lower bounds.
//!
//! IDA* over all 92 moves. Above the ball's radius the heuristic is the largest of
//! three tables built with all 92 moves (so admissible): the K4 orientation (distance
//! to H1), the H1/KI quotient and the C3 orientation. A node with at most the ball's
//! radius left is decided by the ball (every symmetry class within its radius), and its
//! solutions are completed by walking down the ball's distances.
//!
//! Iteration `d` finds every move sequence of exactly `d` moves that solves the state,
//! with no two consecutive moves on the same cell (such a pair is one move or none).
//! The first iteration with a solution gives optimal solutions; later ones give the
//! next shortest. An iteration that completes without a solution proves that the
//! distance exceeds `d`.
//!
//! Reach on this hardware: see docs/design/optimal.md.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hypersolve_core::kernels::{self, Kernel, WithKernel};
use hypersolve_core::sequence::SequenceFilter;
use hypersolve_core::symmetry::Symmetry;
use hypersolve_core::{Cube, Move, N_MOVES};
use hypersolve_tables::class_ball::{ClassBall, class_key};
use hypersolve_tables::coord::{C3Orientation, Coordinate, K4Orientation};
use hypersolve_tables::file::FileError;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::subgroup::HiKiQuotient;
use hypersolve_tables::table::{BuildOptions, DepthTable, Encoding, NibbleView, WindowView};

use crate::stop::Stop;

/// Radius of the class ball by default (116.5M classes, 548 MB).
pub const BALL_RADIUS: u8 = 6;

/// Radii to choose from. Below 4 there is nothing left to save.
pub const BALL_RADII: std::ops::RangeInclusive<u8> = 4..=7;

/// Which tables to load, trading memory for speed. The results are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptimalConfig {
    /// Radius of the class ball, in [`BALL_RADII`]. The search stops this many moves
    /// short, so each step up searches many fewer nodes, but takes about 60 times the
    /// memory ([`ClassBall::bytes_for`]): 9 MB for 5, 548 MB for 6, and about 33 GB
    /// for 7 (and a little more while building it).
    pub ball_radius: u8,
    /// Copy the tables into memory (in huge pages, which are faster to probe).
    /// Otherwise they stay mapped from disk, in memory the OS can take back.
    pub resident: bool,
}

impl Default for OptimalConfig {
    fn default() -> Self {
        OptimalConfig {
            ball_radius: BALL_RADIUS,
            resident: true,
        }
    }
}

/// Tables for optimal search, all built with the 92 moves; about 790 MB.
#[derive(Debug)]
pub struct OptimalTables {
    /// Distance to H1 (K4 orientation), as [`Encoding::Window`] from [`K4_BASE`]: no
    /// context is needed to read it, so it also bounds other symmetry views.
    pub k4: DepthTable,
    /// H1/KI quotient (Nibble).
    pub h1_ki: DepthTable,
    /// C3 orientation (Nibble).
    pub c3: DepthTable,
    /// Every symmetry class within a radius ([`OptimalConfig::ball_radius`]).
    pub ball: ClassBall,
}

impl OptimalTables {
    /// Loads the tables from `store`, building and saving any that are missing.
    pub fn load(store: &TableStore, options: BuildOptions<'_>) -> Result<OptimalTables, FileError> {
        OptimalTables::load_with(store, options, OptimalConfig::default())
    }

    /// Like [`OptimalTables::load`], with a choice of tables.
    pub fn load_with(
        store: &TableStore,
        options: BuildOptions<'_>,
        config: OptimalConfig,
    ) -> Result<OptimalTables, FileError> {
        let all: Vec<Move> = Move::all().collect();
        let o = || options;
        let mut t = OptimalTables {
            k4: store.depth_table(
                "k4",
                &K4Orientation,
                &all,
                Encoding::Window { base: K4_BASE },
                o(),
            )?,
            h1_ki: store.depth_table("h1-ki-92", &HiKiQuotient, &all, Encoding::Nibble, o())?,
            c3: store.depth_table("c3-92", &C3Orientation, &all, Encoding::Nibble, o())?,
            ball: store.class_ball(
                "stm",
                config
                    .ball_radius
                    .clamp(*BALL_RADII.start(), *BALL_RADII.end()),
                o(),
            )?,
        };
        // Every table is probed at random; huge pages avoid a TLB miss per probe.
        if config.resident {
            t.k4.make_resident();
            t.h1_ki.make_resident();
            t.c3.make_resident();
            t.ball.make_resident();
        }
        Ok(t)
    }

    /// Bytes of table data.
    pub fn bytes(&self) -> usize {
        self.k4.bytes() + self.h1_ki.bytes() + self.c3.bytes() + self.ball.bytes()
    }
}

/// K4 distances are stored from 5 (≤ 5) to 8, the largest. Leaves are tested for
/// distance ≤ 7 and inner nodes pruned at 8, so nothing below 5 is needed.
pub const K4_BASE: u8 = 5;

/// Symmetry views tried on leaves after the plain K4 bound, as (inverted, frame),
/// in the order that rejects the most per probe. Each is a conjugate of the
/// leaf or of its inverse, so it has the same distance, but its K4 coordinate (the
/// axis that plays W) differs: together they leave about 1% of leaves for a key.
const VIEWS: [(bool, u16); 7] = [
    (false, 16),
    (true, 16),
    (true, 64),
    (false, 64),
    (true, 0),
    (false, 288),
    (true, 288),
];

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
    /// time: then `solutions` are the shortest, and no other solution is at most
    /// `max_length` long beyond those requested.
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
    filter: SequenceFilter,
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
    k4: WindowView<'a>,
    h1_ki: NibbleView<'a>,
    c3: NibbleView<'a>,
    ball: &'a ClassBall,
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

/// A subtree root of an iteration: the moves to it, its K4 distance and last cell.
#[derive(Clone)]
struct Prefix {
    state: Cube,
    path: Vec<Move>,
    hk: u8,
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

struct Worker<'a, 's, K> {
    k: K,
    v: Views<'a>,
    all: &'a [Move],
    lists: &'a MoveLists,
    filter: &'a SequenceFilter,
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

    #[inline(always)]
    fn bound(&self, c: &Cube, hk: u8) -> u8 {
        let k = self.k;
        hk.max(self.v.h1_ki.get(HiKiQuotient.rank_with(k, c)))
            .max(self.v.c3.get(C3Orientation.rank(c)))
    }

    fn search(&mut self, c: &Cube, hk: u8, left: u8) {
        let k = self.k;
        k.enter(
            #[inline(always)]
            || self.search_body(c, hk, left),
        )
    }

    #[inline(always)]
    fn search_body(&mut self, c: &Cube, hk: u8, left: u8) {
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
        if self.bound(c, hk) > left {
            return;
        }
        // All children at once, then their K4 entries prefetched before any is read:
        // the K4 table is 256 MB, so each probe is a DRAM miss.
        let k = self.k;
        let slot = self.last_face().min(4);
        let lists = self.lists;
        let (moves, cubes) = (&lists.moves[slot], &lists.cubes[slot]);
        let n = moves.len();
        let mut children = [Cube::SOLVED; N_MOVES];
        let mut ranks = [0u64; N_MOVES];
        let allowed = self.allowed();
        let is_allowed = |i: usize| allowed >> moves[i].index() & 1 == 1;
        k.then_batch(c, cubes, &mut children[..n]);
        for i in 0..n {
            if is_allowed(i) {
                ranks[i] = K4Orientation.rank_with(k, &children[i]);
                self.v.k4.prefetch(ranks[i]);
            }
        }
        // Survivors of the sequence filter and the K4 bound.
        let mut keep = [(0u8, 0u8); N_MOVES];
        let mut kept = 0;
        for (i, &rank) in ranks[..n].iter().enumerate() {
            if !is_allowed(i) {
                continue;
            }
            let hk2 = self.v.k4.bound(rank);
            if hk2 < left {
                keep[kept] = (i as u8, hk2);
                kept += 1;
            }
        }
        if left - 1 <= self.v.ball.radius() {
            self.leaves(c, moves, &children, &keep[..kept], left - 1);
            return;
        }
        for &(i, hk2) in &keep[..kept] {
            let i = usize::from(i);
            self.path.push(moves[i]);
            self.search(&children[i], hk2, left - 1);
            self.path.pop();
            if self.stopped {
                return;
            }
        }
    }

    /// Children with `left` moves left, inside the ball's radius, that passed the K4
    /// bound: then the K4 bound of each symmetry view in [`VIEWS`], then the ball.
    /// Every stage prefetches its probes for all survivors before reading any.
    #[inline(always)]
    fn leaves(
        &mut self,
        parent: &Cube,
        moves: &[Move],
        children: &[Cube; N_MOVES],
        keep: &[(u8, u8)],
        left: u8,
    ) {
        let k = self.k;
        // Survivors, as indices into `children`, with their states (or inverses)
        // packed for batched conjugation.
        let mut alive = [0u8; N_MOVES];
        let mut n = 0;
        for &(i, _) in keep {
            alive[n] = i;
            n += 1;
        }
        let mut packed = [Cube::SOLVED; N_MOVES];
        let mut images = [Cube::SOLVED; N_MOVES];
        let mut inverted_now = None;
        let parent_inverse = parent.inverse();
        let mut ranks = [0u64; N_MOVES];
        for &(inverted, frame) in &VIEWS {
            if n == 0 {
                return;
            }
            if inverted_now != Some(inverted) {
                for (j, &i) in alive[..n].iter().enumerate() {
                    let i = usize::from(i);
                    packed[j] = if inverted {
                        // (P m)⁻¹ = m⁻¹ P⁻¹.
                        k.then(moves[i].inverse().cube(), &parent_inverse)
                    } else {
                        children[i]
                    };
                }
                inverted_now = Some(inverted);
            }
            let s = Symmetry::new(frame).expect("a frame index");
            Cube::images(&packed[..n], s, &mut images);
            for j in 0..n {
                ranks[j] = K4Orientation.rank_with(k, &images[j]);
                self.v.k4.prefetch(ranks[j]);
            }
            let mut m = 0;
            for j in 0..n {
                if self.v.k4.within(ranks[j], left) {
                    alive[m] = alive[j];
                    packed[m] = packed[j];
                    m += 1;
                }
            }
            n = m;
        }
        let mut keys = [0u64; N_MOVES];
        for (j, &i) in alive[..n].iter().enumerate() {
            keys[j] = class_key(&children[usize::from(i)]);
            self.v.ball.prefetch_key(keys[j]);
        }
        self.nodes += n as u64;
        let lists = self.lists;
        let moves = &lists.moves[self.last_face().min(4)];
        for (j, &i) in alive[..n].iter().enumerate() {
            if self.v.ball.get_key(keys[j]).is_some_and(|d| d <= left) {
                let i = usize::from(i);
                self.path.push(moves[i]);
                self.tails(&children[i], left);
                self.path.pop();
                if self.should_stop() {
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
            w.search(&p.state, p.hk, self.left);
            if w.stopped {
                break;
            }
        }
        w.nodes
    }
}

impl OptimalSolver {
    pub fn new(tables: OptimalTables) -> OptimalSolver {
        OptimalSolver {
            tables,
            all: Move::all().collect(),
            lists: MoveLists::new(),
            filter: SequenceFilter::new(&Move::all().collect::<Vec<_>>()),
        }
    }

    pub fn tables(&self) -> &OptimalTables {
        &self.tables
    }

    fn views(&self) -> Views<'_> {
        let t = &self.tables;
        Views {
            k4: t.k4.window().expect("K4 is a Window table"),
            h1_ki: t.h1_ki.nibble().expect("nibble table"),
            c3: t.c3.nibble().expect("nibble table"),
            ball: &t.ball,
        }
    }

    /// The largest of the table bounds (a lower bound on the distance).
    pub fn lower_bound(&self, c: &Cube) -> usize {
        if let Some(d) = self.tables.ball.get(c) {
            return usize::from(d);
        }
        let v = self.views();
        let h =
            v.k4.bound(K4Orientation.rank(c))
                .max(v.h1_ki.get(HiKiQuotient.rank(c)))
                .max(v.c3.get(C3Orientation.rank(c)));
        usize::from(h.max(self.tables.ball.radius() + 1))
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
            deadline: options.time_limit.map(|d| start + d),
            external_stop,
            user_stop: options.stop.as_ref().map(Stop::flag),
            wanted: options.max_solutions.max(1),
            found: Mutex::new(Vec::new()),
            on_solution: Mutex::new(on_solution),
        };
        let v = self.views();
        let max_length = options.max_length.unwrap_or(64).min(64) as u8;
        let hk = v.k4.bound(K4Orientation.rank(cube));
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
            nodes += self.iteration(cube, hk, d, options.threads.max(1), v, &shared);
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

    /// One IDA* iteration: every solution of exactly `d` moves, split over threads by
    /// the first moves.
    fn iteration(
        &self,
        cube: &Cube,
        hk: u8,
        d: u8,
        threads: usize,
        v: Views<'_>,
        shared: &Shared<'_>,
    ) -> u64 {
        let r = v.ball.radius();
        // Subtree roots two moves deep (about 6,000), or fewer near the ball.
        let depth = d.saturating_sub(r).min(2);
        let mut prefixes = vec![Prefix {
            state: *cube,
            path: Vec::new(),
            hk,
        }];
        for level in 0..depth {
            let left = d - level;
            let mut next = Vec::new();
            for p in &prefixes {
                let allowed = allowed_after(&self.filter, &p.path);
                for &m in &self.all {
                    if allowed >> m.index() & 1 == 0 {
                        continue;
                    }
                    let state = p.state.apply(m);
                    let hk2 = v.k4.bound(K4Orientation.rank(&state));
                    if hk2 >= left {
                        continue;
                    }
                    let mut path = p.path.clone();
                    path.push(m);
                    next.push(Prefix {
                        state,
                        path,
                        hk: hk2,
                    });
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
                        filter: &self.filter,
                        shared,
                        original: *cube,
                        prefixes: &prefixes,
                        next: &next,
                        left: d - depth,
                    };
                    scope.spawn(move || kernels::dispatch(job))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("optimal worker panicked"))
                .sum()
        })
    }
}
