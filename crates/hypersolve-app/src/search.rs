//! Searches for paths, run in the background, and the solver tables they share.
//!
//! One search runs two solvers at once: the fast one finds short paths and keeps
//! improving them, and the optimal one rules out lengths from the shortest up (and
//! lists the shortest paths once it reaches them). Either can be turned off, and
//! each has its own tables, loaded on first use and dropped when their settings
//! change.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use hypersolve::goal::GoalSolver;
use hypersolve::{
    DistanceTable, FastConfig, FastOptions, FastSolver, FastTables, OptimalConfig, OptimalOptions,
    OptimalSolver, OptimalTables, Stop,
};
use hypersolve_core::Move;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::{BuildOptions, TableEvent, TableStage};
use serde::{Deserialize, Serialize};

use crate::problem::Query;

/// The distance table of the lower bound search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Distances {
    Small,
    Medium,
    #[default]
    Large,
}

impl Distances {
    pub fn table(self) -> DistanceTable {
        match self {
            Distances::Small => DistanceTable::Small,
            Distances::Medium => DistanceTable::Medium,
            Distances::Large => DistanceTable::Large,
        }
    }
}

/// Which solvers to use, and how. The answers don't depend on these, only how soon
/// they come and how much memory they take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SolverSettings {
    pub fast: bool,
    pub optimal: bool,
    /// Threads for each solver; `None` for one per CPU thread.
    pub fast_threads: Option<usize>,
    pub optimal_threads: Option<usize>,
    /// Whether the fast solver also searches in two phases, which takes a larger table.
    pub two_phase: bool,
    pub distances: Distances,
    /// Copy tables into memory, rather than mapping them from disk.
    pub resident: bool,
    /// Load tables when the app starts, rather than for the first search.
    pub preload: bool,
    /// Where tables are kept; empty for the default.
    pub folder: String,
}

impl Default for SolverSettings {
    fn default() -> Self {
        SolverSettings {
            fast: true,
            optimal: true,
            fast_threads: None,
            optimal_threads: None,
            two_phase: true,
            distances: Distances::default(),
            resident: true,
            preload: false,
            folder: String::new(),
        }
    }
}

impl SolverSettings {
    pub fn folder(&self) -> PathBuf {
        match self.folder.trim() {
            "" => TableStore::default_dir(),
            f => PathBuf::from(f),
        }
    }

    fn fast_config(&self) -> FastConfig {
        FastConfig {
            two_phase: self.two_phase,
            resident: self.resident,
        }
    }

    fn config(&self) -> OptimalConfig {
        OptimalConfig {
            table: self.distances.table(),
            resident: self.resident,
        }
    }
}

/// When a search is done.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Seconds, not counting loading; `None` for no limit.
    pub time: Option<f32>,
    /// Only look for paths of at most this many twists.
    pub length: Option<usize>,
    /// How many of the shortest paths to find: 1 stops at a proven shortest.
    pub wanted: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            time: Some(30.0),
            length: None,
            wanted: 1,
        }
    }
}

/// What one of the solvers is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Off,
    Loading,
    Running,
    Done,
    Failed(String),
}

impl Phase {
    fn is_active(&self) -> bool {
        matches!(self, Phase::Loading | Phase::Running)
    }
}

/// What a search has found so far.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub fast: Phase,
    pub optimal: Phase,
    /// Paths found, shortest first.
    pub paths: Vec<Vec<Move>>,
    /// Proven: no path is shorter than this.
    pub lower: usize,
    /// Whether the user stopped it.
    pub stopped: bool,
    /// Whether every path that was asked for was found (or proven not to exist).
    pub complete: bool,
    /// Whether the fast solver ran out of paths to try before any limit on time.
    pub exhausted: bool,
    /// Paths proven to be the shortest ones.
    pub proven: usize,
    /// How long it took to prove the shortest path.
    pub proven_after: Option<Duration>,
    started: Option<Instant>,
    ended: Option<Instant>,
}

impl Status {
    pub fn is_running(&self) -> bool {
        self.fast.is_active() || self.optimal.is_active()
    }

    /// Whether every solver in use is still waiting for its tables.
    pub fn is_loading(&self) -> bool {
        self.is_running() && self.fast != Phase::Running && self.optimal != Phase::Running
    }

    /// Time since the first solver started.
    pub fn elapsed(&self) -> Duration {
        self.started.map_or(Duration::ZERO, |s| {
            self.ended.unwrap_or_else(Instant::now) - s
        })
    }

    /// The length of the shortest path found.
    pub fn upper(&self) -> Option<usize> {
        self.paths.first().map(Vec::len)
    }

    /// Whether the shortest path found is proven shortest.
    pub fn is_exact(&self) -> bool {
        self.upper().is_some_and(|u| u <= self.lower)
    }

    /// The distance between the ends, as far as it is known.
    pub fn distance(&self) -> Option<String> {
        match (self.upper(), self.lower) {
            (Some(u), l) if u <= l => Some(format!("{u}")),
            (Some(u), 0) => Some(format!("at most {u}")),
            (Some(u), l) => Some(format!("{l} to {u}")),
            (None, 0) => None,
            (None, l) => Some(format!("at least {l}")),
        }
    }

    fn add(&mut self, path: &[Move]) {
        if self.paths.iter().any(|p| p == path) {
            return;
        }
        // After those as short, which were found first.
        let at = self.paths.partition_point(|p| p.len() <= path.len());
        self.paths.insert(at, path.to_vec());
    }
}

/// A search in the background. Dropping it stops it.
#[derive(Debug)]
pub struct Search {
    /// What it answers, for any problem that asks this.
    pub query: Query,
    /// The limits it was started with.
    pub limits: Limits,
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    status: Mutex<Status>,
    /// One for each solver: the fast one stops once the distance is known.
    fast: Stop,
    optimal: Stop,
    /// Set when its results aren't wanted any more.
    dropped: AtomicBool,
}

impl Shared {
    fn dropped(&self) -> bool {
        self.dropped.load(Ordering::Relaxed)
    }

    fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status());
        repaint();
    }

    /// Sets the phase of a solver, unless it is stopped. (That is done with the status
    /// locked, so nothing is running again after it.)
    fn enter(&self, stop: &Stop, of: fn(&mut Status) -> &mut Phase, phase: Phase) {
        self.update(|s| {
            if !stop.is_stopped() {
                if phase == Phase::Running {
                    begin(s);
                }
                *of(s) = phase;
            }
        });
    }
}

fn fast(s: &mut Status) -> &mut Phase {
    &mut s.fast
}

fn optimal(s: &mut Status) -> &mut Phase {
    &mut s.optimal
}

/// Runs a solver, and says so if it crashes or can't do it.
fn run_solver(
    shared: &Shared,
    of: fn(&mut Status) -> &mut Phase,
    run: impl FnOnce() -> Result<(), String>,
) {
    let r = catch_unwind(AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err("The solver crashed".to_owned()));
    shared.update(|s| {
        *of(s) = match r {
            Ok(()) => Phase::Done,
            Err(why) => Phase::Failed(why),
        };
        end(s);
    });
}

impl Search {
    pub fn start(query: Query, settings: &SolverSettings, limits: &Limits) -> Search {
        let limits = Limits {
            wanted: limits.wanted.max(1),
            ..*limits
        };
        let phase = |on: bool| if on { Phase::Loading } else { Phase::Off };
        let shared = Arc::new(Shared {
            status: Mutex::new(Status {
                fast: phase(settings.fast),
                optimal: phase(settings.optimal),
                ..Status::default()
            }),
            fast: Stop::new(),
            optimal: Stop::new(),
            dropped: AtomicBool::new(false),
        });
        // Both searches for a goal use the tables made for it.
        let task = Arc::new(Task {
            query: query.clone(),
            tables: OnceLock::new(),
        });
        if settings.fast {
            let (s, settings, task) = (shared.clone(), settings.clone(), task.clone());
            std::thread::spawn(move || {
                run_solver(&s, fast, || run_fast(&task, &settings, &limits, &s));
            });
        }
        if settings.optimal {
            let (s, settings) = (shared.clone(), settings.clone());
            std::thread::spawn(move || {
                run_solver(&s, optimal, || run_optimal(&task, &settings, &limits, &s));
            });
        }
        Search {
            query,
            limits,
            shared,
        }
    }

    pub fn status(&self) -> Status {
        self.shared.status().clone()
    }

    /// Stops, keeping what was found.
    pub fn stop(&self) {
        self.shared.update(|s| {
            s.stopped = s.is_running();
            // Tables keep loading, for the next search.
            for phase in [&mut s.fast, &mut s.optimal] {
                if *phase == Phase::Loading {
                    *phase = Phase::Done;
                }
            }
            end(s);
            self.shared.fast.stop();
            self.shared.optimal.stop();
        });
    }
}

#[cfg(test)]
impl Search {
    /// As if a solver had found `path`.
    pub fn add(&self, path: &[Move]) {
        self.shared.update(|s| s.add(path));
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.shared.dropped.store(true, Ordering::Relaxed);
        self.shared.fast.stop();
        self.shared.optimal.stop();
    }
}

fn time_limit(limits: &Limits) -> Option<Duration> {
    // One too long for a duration is no limit.
    let time = limits.time?.max(0.05);
    Duration::try_from_secs_f32(time).ok()
}

pub fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

fn begin(s: &mut Status) {
    s.started.get_or_insert_with(Instant::now);
}

fn end(s: &mut Status) {
    if !s.is_running() && s.ended.is_none() {
        s.ended = Some(Instant::now());
    }
}

/// A query, and the solver for its goal once it is made.
struct Task {
    query: Query,
    /// `None` if no state looks like the goal.
    tables: OnceLock<Option<GoalSolver>>,
}

impl Task {
    /// The solver for the goal, if there is one. `None` too if `stop` is set before it is
    /// made.
    fn goal_solver(&self, stop: &Stop) -> Result<Option<&GoalSolver>, String> {
        // Making one takes every core.
        static MAKING: Mutex<()> = Mutex::new(());
        if self.query.is_open() && self.tables.get().is_none() && !stop.is_stopped() {
            let _making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
            if self.tables.get().is_none() && !stop.is_stopped() {
                let solver = match &self.query {
                    Query::Solve(_) => return Ok(None),
                    Query::Reach(cube, goal) => GoalSolver::new(cube, goal, cpus()),
                    Query::Between(from, to) => GoalSolver::between(from, to, cpus()),
                };
                let _ = self.tables.set(solver);
            }
        }
        match self.tables.get() {
            // Not every such painting is told when it is painted.
            Some(None) => Err("No state looks like what is painted".to_owned()),
            made => Ok(made.and_then(Option::as_ref)),
        }
    }
}

fn run_fast(
    task: &Task,
    settings: &SolverSettings,
    limits: &Limits,
    shared: &Shared,
) -> Result<(), String> {
    let Some(solver) = fast_solver(settings, &|| !shared.dropped()) else {
        return Ok(());
    };
    let goal_solver = task.goal_solver(&shared.fast)?;
    if !shared.fast.is_stopped() {
        shared.enter(&shared.fast, fast, Phase::Running);
        let threads = settings.fast_threads.unwrap_or_else(cpus);
        let mut found = |m: &[Move]| {
            shared.update(|s| s.add(m));
            settle(shared, limits);
        };
        if let Query::Solve(cube) = &task.query {
            let options = FastOptions {
                threads,
                images: None,
                time_limit: time_limit(limits),
                max_length: limits.length,
                stop: Some(shared.fast.clone()),
                ..FastOptions::default()
            };
            let r = solver.solve_with(cube, &options, &mut found);
            shared.update(|s| s.exhausted = r.exhausted);
        } else if let Some(goal) = goal_solver {
            let (time, stop) = (time_limit(limits), Some(&shared.fast));
            let done = goal.improve(
                Some(&solver),
                threads,
                limits.length,
                time,
                stop,
                &mut found,
            );
            shared.update(|s| s.exhausted = done);
        }
    }
    Ok(())
}

fn run_optimal(
    task: &Task,
    settings: &SolverSettings,
    limits: &Limits,
    shared: &Shared,
) -> Result<(), String> {
    // The fast solver's tables first: they give a path while the others load.
    while shared.status().fast == Phase::Loading && !shared.dropped() {
        std::thread::sleep(Duration::from_millis(5));
    }
    // A goal has tables of its own, and only needs these if little is open.
    let solver = match &task.query {
        Query::Solve(cube) => match optimal_solver(settings, &|| !shared.dropped()) {
            Some(solver) => Some((solver, cube)),
            None => return Ok(()),
        },
        _ => None,
    };
    let goal_solver = task.goal_solver(&shared.optimal)?;
    if !shared.optimal.is_stopped() {
        shared.enter(&shared.optimal, optimal, Phase::Running);
        let deadline = time_limit(limits).and_then(|t| Instant::now().checked_add(t));
        let options = OptimalOptions {
            threads: settings.optimal_threads.unwrap_or_else(cpus),
            max_solutions: limits.wanted,
            max_length: limits.length,
            time_limit: time_limit(limits),
            stop: Some(shared.optimal.clone()),
        };
        let mut found = |m: &[Move]| {
            shared.update(|s| {
                s.add(m);
                s.proven += 1;
                // In order of length, so the first one is a shortest.
                s.lower = s.lower.max(s.paths[0].len());
            });
            settle(shared, limits);
        };
        let mut depth = |d: usize| {
            shared.update(|s| s.lower = s.lower.max(d));
            settle(shared, limits);
        };
        let r = match (goal_solver, solver) {
            (Some(goal), _) => {
                let load = || {
                    shared.enter(&shared.optimal, optimal, Phase::Loading);
                    let solver = optimal_solver_until(settings, &shared.optimal, deadline);
                    shared.enter(&shared.optimal, optimal, Phase::Running);
                    solver
                };
                goal.solve_with_progress(&options, Some(&load), &mut found, &mut depth)
            }
            (None, Some((solver, cube))) => {
                solver.solve_with_progress(cube, &options, &mut found, &mut depth)
            }
            (None, None) => unreachable!("a goal has its solver"),
        };
        shared.update(|s| {
            s.lower = s.lower.max(r.lower_bound);
            s.complete |= r.finished;
        });
        settle(shared, limits);
        // Whether or not it found any, the fast solver has nothing to add.
        if r.finished {
            shared.fast.stop();
        }
    }
    Ok(())
}

/// Once the shortest length is known, the fast solver has nothing to add; if only one
/// path was wanted, neither has the optimal one.
fn settle(shared: &Shared, limits: &Limits) {
    let mut status = shared.status();
    if status.is_exact() {
        let elapsed = status.elapsed();
        status.proven_after.get_or_insert(elapsed);
        shared.fast.stop();
        if limits.wanted <= 1 {
            status.complete = true;
            shared.optimal.stop();
            // It needn't wait for its tables.
            if status.optimal == Phase::Loading {
                status.optimal = Phase::Done;
            }
        }
    }
}

static CONTEXT: OnceLock<egui::Context> = OnceLock::new();

/// Lets searches repaint the window when they find something.
pub fn set_context(ctx: &egui::Context) {
    let _ = CONTEXT.set(ctx.clone());
}

pub fn repaint() {
    if let Some(ctx) = CONTEXT.get() {
        ctx.request_repaint();
    }
}

/// A solver kept in memory with the settings its tables were loaded with.
struct Slot<K, S>(Mutex<Option<(K, Arc<S>)>>);

impl<K: PartialEq, S> Slot<K, S> {
    const fn new() -> Self {
        Slot(Mutex::new(None))
    }

    fn lock(&self) -> MutexGuard<'_, Option<(K, Arc<S>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The solver for `key`, made with `load` if it isn't the one in memory. One
    /// solver loads at a time: building tables takes every core and much memory. `None` if it
    /// isn't `wanted` any more when its turn comes.
    fn get(&self, key: K, wanted: &dyn Fn() -> bool, load: impl FnOnce() -> S) -> Option<Arc<S>> {
        static LOADER: Mutex<()> = Mutex::new(());
        let _loading = LOADER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, s)) = &*self.lock()
            && *k == key
        {
            return Some(s.clone());
        }
        if !wanted() {
            return None;
        }
        // Free the old tables first.
        *self.lock() = None;
        let done = DoneLoading;
        let solver = Arc::new(load());
        drop(done);
        *self.lock() = Some((key, solver.clone()));
        Some(solver)
    }

    fn bytes(&self, of: impl FnOnce(&S) -> usize) -> usize {
        self.lock().as_ref().map_or(0, |(_, s)| of(s))
    }
}

static FAST: Slot<(PathBuf, FastConfig), FastSolver> = Slot::new();
static OPTIMAL: Slot<(PathBuf, OptimalConfig), OptimalSolver> = Slot::new();

/// Bytes of tables in use by the fast and optimal solvers.
pub fn loaded_bytes() -> (usize, usize) {
    (
        FAST.bytes(|s| s.tables().bytes()),
        OPTIMAL.bytes(|s| s.tables().bytes()),
    )
}

/// Loads the tables of the solvers in use, in the background.
pub fn preload(settings: &SolverSettings) {
    let settings = settings.clone();
    std::thread::spawn(move || {
        if settings.fast {
            fast_solver(&settings, &|| true);
        }
        if settings.optimal {
            optimal_solver(&settings, &|| true);
        }
        repaint();
    });
}

/// Frees the tables (once no search is using them).
pub fn unload() {
    *FAST.lock() = None;
    *OPTIMAL.lock() = None;
}

/// The table being loaded or built now, for the status line.
pub fn loading() -> Option<String> {
    LOADING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

static LOADING: Mutex<Option<String>> = Mutex::new(None);

/// Clears [`LOADING`] when dropped, so also after a crash.
struct DoneLoading;

impl Drop for DoneLoading {
    fn drop(&mut self) {
        *LOADING.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn table_name(name: &str) -> &'static str {
    if name.ends_with("-classes") || name.contains("-cells-") {
        "the distance table"
    } else if name == "h1-ball" {
        "the two-phase table"
    } else {
        "the fast solver's tables"
    }
}

/// Why tables that had to be built couldn't be saved, by their folder and name.
static NOT_SAVED: Mutex<BTreeMap<(PathBuf, String), String>> = Mutex::new(BTreeMap::new());

/// What went wrong, if tables couldn't be saved in the folder of `settings`.
pub fn not_saved(settings: &SolverSettings) -> Option<String> {
    let not_saved = NOT_SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let folder = settings.folder();
    let (_, why) = not_saved.iter().find(|((f, _), _)| *f == folder)?;
    Some(format!(
        "The solvers' tables could not be saved, so they will be built again next time. {why}"
    ))
}

fn on_table(folder: &Path, e: TableEvent<'_>) {
    let mut not_saved = NOT_SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let table = (folder.to_owned(), e.name.to_owned());
    not_saved.remove(&table);
    let text = match e.stage {
        TableStage::Loading => "Loading tables".to_owned(),
        TableStage::Waiting => "Waiting for tables that are being built".to_owned(),
        TableStage::Building => format!("Building {} (first time only)", table_name(e.name)),
        TableStage::NotSaved(why) => {
            not_saved.insert(table, why.to_string());
            repaint();
            return;
        }
    };
    *LOADING.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    repaint();
}

/// Calls `load` with the folder's tables and how to report on them.
fn with_store<T>(folder: PathBuf, load: impl FnOnce(&TableStore, BuildOptions<'_>) -> T) -> T {
    let on_table = |e: TableEvent<'_>| on_table(&folder, e);
    let options = BuildOptions {
        on_table: Some(&on_table),
        ..BuildOptions::default()
    };
    load(&TableStore::new(&folder), options)
}

fn fast_solver(settings: &SolverSettings, wanted: &dyn Fn() -> bool) -> Option<Arc<FastSolver>> {
    let (folder, config) = (settings.folder(), settings.fast_config());
    FAST.get((folder.clone(), config), wanted, || {
        with_store(folder, |store, options| {
            FastSolver::new(FastTables::load_with(store, options, config))
        })
    })
}

fn optimal_solver(
    settings: &SolverSettings,
    wanted: &dyn Fn() -> bool,
) -> Option<Arc<OptimalSolver>> {
    let (folder, config) = (settings.folder(), settings.config());
    OPTIMAL.get((folder.clone(), config), wanted, || {
        with_store(folder, |store, options| {
            OptimalSolver::new(OptimalTables::load_with(store, options, config))
        })
    })
}

/// The same, but only waited for until `stop` is set or the `deadline` passes.
fn optimal_solver_until(
    settings: &SolverSettings,
    stop: &Stop,
    deadline: Option<Instant>,
) -> Option<Arc<OptimalSolver>> {
    let loading = std::thread::spawn({
        let (settings, stop) = (settings.clone(), stop.clone());
        move || optimal_solver(&settings, &|| !stop.is_stopped())
    });
    while !loading.is_finished() {
        if stop.is_stopped() || deadline.is_some_and(|d| Instant::now() >= d) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    loading.join().ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::{Base, Endpoint, Problem, after};
    use hypersolve_core::notation::parse_sequence;

    fn finish(p: &Problem, settings: &SolverSettings, limits: &Limits) -> Status {
        let search = Search::start(p.query().unwrap(), settings, limits);
        loop {
            let s = search.status();
            if !s.is_running() {
                return s;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn end(text: &str) -> Endpoint {
        Endpoint {
            twists: parse_sequence(text).unwrap(),
            ..Endpoint::default()
        }
    }

    /// Needs the solver tables (built on first run): `cargo test -- --ignored`. One
    /// test, so that the solvers aren't loaded twice at once.
    #[test]
    #[ignore = "loads 2.7 GB of solver tables"]
    fn searches_find_and_bound_paths() {
        let on = SolverSettings::default();
        let limits = Limits {
            time: Some(5.0),
            length: None,
            wanted: 4,
        };
        // Between two states, held differently: the distance is found, and every
        // path arrives.
        let p = Problem {
            from: end("RU LF2 xy OB"),
            to: end("UF zw IR"),
        };
        let s = finish(&p, &on, &limits);
        assert!(s.is_exact() && s.complete, "{s:?}");
        assert!(s.upper().unwrap() <= 5 && s.proven == 4 && s.proven_after.is_some());
        assert!(s.paths.is_sorted_by_key(Vec::len));
        for m in &s.paths {
            let path = p.path(m).unwrap();
            assert_eq!(after(p.from.state().unwrap(), &path), p.to.state().unwrap());
        }

        // Nothing within one less than the distance.
        let d = s.upper().unwrap();
        let bounded = Limits {
            length: Some(d - 1),
            ..limits
        };
        let none = finish(&p, &on, &bounded);
        assert!(none.complete && none.paths.is_empty());
        assert_eq!(none.lower, d);

        // Shortening a wasteful sequence, one path wanted.
        let mut p = Problem {
            from: end("RU RU UF UB RU RU"),
            ..Problem::default()
        };
        p.shorten(crate::panels::ends::End::From);
        let s = finish(
            &p,
            &on,
            &Limits {
                wanted: 1,
                ..limits
            },
        );
        assert_eq!((s.upper(), s.complete), (Some(0), true));

        // A random state: bounds from both sides, and either solver alone.
        let from = Endpoint {
            base: Base::Random,
            ..Endpoint::default()
        };
        let p = Problem {
            from,
            ..Problem::default()
        };
        let short = Limits {
            time: Some(0.7),
            ..limits
        };
        let s = finish(&p, &on, &short);
        assert!(s.lower >= 9 && s.upper().is_some_and(|u| u > s.lower));
        assert!(!s.complete);
        let fast_only = SolverSettings {
            optimal: false,
            two_phase: false,
            ..on.clone()
        };
        let s = finish(&p, &fast_only, &short);
        assert_eq!((s.lower, s.optimal.clone()), (0, Phase::Off));
        assert!(s.upper().is_some());
        // Running out of paths isn't running out of time.
        let near = Limits {
            length: Some(5),
            ..limits
        };
        let s = finish(&p, &fast_only, &near);
        assert!(s.exhausted && s.paths.is_empty(), "{s:?}");

        // To a goal: both searches agree, and each does alone.
        let mut p = p;
        p.to.base = Base::Painted;
        p.to.painting = hypersolve_core::oracle::Oracle::SOLVED.stickers().map(Some);
        p.to.painting[16..].fill(None);
        let mut distance = None;
        for (fast, optimal) in [(true, true), (false, true), (true, false)] {
            let settings = SolverSettings {
                fast,
                optimal,
                ..on.clone()
            };
            let limits = Limits {
                wanted: 1,
                ..limits
            };
            let s = finish(&p, &settings, &limits);
            assert_eq!(s.complete, optimal, "{s:?}");
            // Proven by the first, and all the last has to do is get there.
            let d = *distance.get_or_insert(s.upper().unwrap());
            assert!(s.upper() >= Some(d) && (!optimal || s.upper() == Some(d)));
            assert!(optimal || s.exhausted, "{s:?}");
            let path = p.path(&s.paths[0]).unwrap();
            let end = after(p.from.state().unwrap(), &path).stickers().map(Some);
            assert_eq!(end[..16], p.to.painting[..16]);
        }
        // From a painting to itself: nothing to do, then ways that keep it.
        let kept = Problem {
            from: p.to.clone(),
            to: p.to.clone(),
        };
        let s = finish(&kept, &on, &limits);
        assert!(
            s.complete && s.paths[0].is_empty() && s.paths.len() == 4,
            "{s:?}"
        );
        for m in &s.paths {
            let (start, path) = kept.route(m).unwrap();
            for state in [start, after(start, &path)] {
                assert_eq!(state.stickers().map(Some)[..16], p.to.painting[..16]);
            }
        }

        // Between two paintings, the four pieces moved to other places.
        let moved = after(
            hypersolve_core::oracle::Oracle::SOLVED,
            &parse_sequence("RU LF2 OB").unwrap(),
        );
        p.from = p.to.clone();
        p.from.painting = moved.stickers().map(Some);
        p.from.painting[..24].fill(None);
        let s = finish(&p, &on, &limits);
        assert!(s.is_exact() && s.upper().unwrap() <= 3, "{s:?}");
        for m in &s.paths {
            let (start, path) = p.route(m).unwrap();
            let end = after(start, &path).stickers().map(Some);
            assert_eq!(start.stickers().map(Some)[24..], p.from.painting[24..]);
            assert_eq!(end[..16], p.to.painting[..16]);
        }
        p = Problem {
            from: Endpoint {
                base: Base::Random,
                ..Endpoint::default()
            },
            ..Problem::default()
        };

        // Changing tables replaces them; unloading frees them.
        let large = loaded_bytes().1;
        let small = SolverSettings {
            fast: false,
            distances: Distances::Small,
            ..on
        };
        let s = finish(&p, &small, &short);
        assert!(s.lower >= 8 && s.paths.is_empty());
        assert!(loaded_bytes().1 < large / 2);
        unload();
        assert_eq!(loaded_bytes(), (0, 0));
    }

    #[test]
    fn distances_read_well() {
        let mut s = Status::default();
        let m: Vec<Move> = Move::all().take(3).collect();
        assert_eq!(s.distance(), None);
        s.lower = 2;
        assert_eq!(s.distance().unwrap(), "at least 2");
        s.add(&m);
        s.add(&m);
        assert_eq!(s.paths.len(), 1);
        assert_eq!(s.distance().unwrap(), "2 to 3");
        s.lower = 3;
        assert_eq!(s.distance().unwrap(), "3");
    }
}
