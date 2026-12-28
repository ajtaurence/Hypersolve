//! Searches for paths, run in the background, and the solver tables they share.
//!
//! One search runs two solvers at once: the fast one finds short paths and keeps
//! improving them, and the optimal one rules out lengths from the shortest up (and
//! lists the shortest paths once it reaches them). Either can be turned off, and
//! each has its own tables, loaded on first use and dropped when their settings
//! change.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use hypersolve::{
    DistanceTable, FastConfig, FastOptions, FastSolver, FastTables, OptimalConfig, OptimalOptions,
    OptimalSolver, OptimalTables, Stop,
};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::{BuildOptions, TableEvent};
use serde::{Deserialize, Serialize};

use crate::frontier;

/// Which solvers to use, and how. The answers don't depend on these, only how soon
/// they come and how much memory they take.
/// The distance table of the lower bound search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Distances {
    Small,
    Medium,
    #[default]
    Large,
    /// The table for [`hypersolve::FRONTIER_RADIUS`], only used once it was built.
    Disk,
}

impl Distances {
    /// The table in memory.
    pub fn table(self) -> DistanceTable {
        match self {
            Distances::Small => DistanceTable::Small,
            Distances::Medium => DistanceTable::Medium,
            Distances::Large | Distances::Disk => DistanceTable::Large,
        }
    }
}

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
            frontier: self.distances == Distances::Disk && frontier::is_built(&self.folder()),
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
    /// The state being solved: the search answers any problem with this cube.
    pub cube: Cube,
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
}

impl Shared {
    fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status());
        repaint();
    }
}

impl Search {
    pub fn start(cube: Cube, settings: &SolverSettings, limits: &Limits) -> Search {
        let mut limits = *limits;
        if cube.is_solved() {
            // Already there: longer ways to do nothing aren't wanted.
            limits.wanted = 1;
        }
        let phase = |on: bool| if on { Phase::Loading } else { Phase::Off };
        let shared = Arc::new(Shared {
            status: Mutex::new(Status {
                fast: phase(settings.fast),
                optimal: phase(settings.optimal),
                ..Status::default()
            }),
            fast: Stop::new(),
            optimal: Stop::new(),
        });
        if settings.fast {
            let (s, settings, limits) = (shared.clone(), settings.clone(), limits);
            std::thread::spawn(move || {
                let run = || run_fast(cube, &settings, &limits, &s);
                if catch_unwind(AssertUnwindSafe(run)).is_err() {
                    s.update(|s| {
                        s.fast = Phase::Failed("The solver crashed".to_owned());
                        end(s);
                    });
                }
            });
        }
        if settings.optimal {
            let (s, settings, limits) = (shared.clone(), settings.clone(), limits);
            std::thread::spawn(move || {
                let run = || run_optimal(cube, &settings, &limits, &s);
                if catch_unwind(AssertUnwindSafe(run)).is_err() {
                    s.update(|s| {
                        s.optimal = Phase::Failed("The solver crashed".to_owned());
                        end(s);
                    });
                }
            });
        }
        Search {
            cube,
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
        });
        self.shared.fast.stop();
        self.shared.optimal.stop();
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.shared.fast.stop();
        self.shared.optimal.stop();
    }
}

fn time_limit(limits: &Limits) -> Option<Duration> {
    limits.time.map(|s| Duration::from_secs_f32(s.max(0.05)))
}

fn cpus() -> usize {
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

fn run_fast(cube: Cube, settings: &SolverSettings, limits: &Limits, shared: &Shared) {
    let result = fast_solver(settings).map(|solver| {
        if shared.fast.is_stopped() {
            return;
        }
        shared.update(|s| {
            s.fast = Phase::Running;
            begin(s);
        });
        let options = FastOptions {
            threads: settings.fast_threads.unwrap_or_else(cpus),
            images: None,
            time_limit: time_limit(limits),
            max_length: limits.length,
            stop: Some(shared.fast.clone()),
            ..FastOptions::default()
        };
        solver.solve_with(&cube, &options, &mut |m| {
            shared.update(|s| s.add(m));
            settle(shared, limits);
        });
    });
    shared.update(|s| {
        s.fast = result.map_or_else(Phase::Failed, |()| Phase::Done);
        end(s);
    });
}

fn run_optimal(cube: Cube, settings: &SolverSettings, limits: &Limits, shared: &Shared) {
    // The fast solver's tables first: they give a path while the others load.
    while shared.status().fast == Phase::Loading {
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = optimal_solver(settings).map(|solver| {
        if shared.optimal.is_stopped() {
            return;
        }
        shared.update(|s| {
            s.optimal = Phase::Running;
            begin(s);
        });
        let options = OptimalOptions {
            threads: settings.optimal_threads.unwrap_or_else(cpus),
            max_solutions: limits.wanted.max(1),
            max_length: limits.length,
            time_limit: time_limit(limits),
            stop: Some(shared.optimal.clone()),
            frontier_memory: spare_memory(6 << 30),
        };
        let r = solver.solve_with_progress(
            &cube,
            &options,
            &mut |m| {
                shared.update(|s| {
                    s.add(m);
                    s.proven += 1;
                    // In order of length, so the first one is a shortest.
                    s.lower = s.lower.max(s.paths[0].len());
                });
                settle(shared, limits);
            },
            &mut |d| {
                shared.update(|s| s.lower = s.lower.max(d));
                settle(shared, limits);
            },
        );
        shared.update(|s| {
            s.lower = s.lower.max(r.lower_bound);
            s.complete |= r.finished;
        });
        settle(shared, limits);
        // Whether or not it found any, the fast solver has nothing to add.
        if r.finished {
            shared.fast.stop();
        }
    });
    shared.update(|s| {
        s.optimal = result.map_or_else(Phase::Failed, |()| Phase::Done);
        end(s);
    });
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
    /// solver loads at a time: building tables takes every core and much memory.
    fn get(&self, key: K, load: impl FnOnce() -> Result<S, String>) -> Result<Arc<S>, String> {
        static LOADER: Mutex<()> = Mutex::new(());
        let _loading = LOADER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, s)) = &*self.lock()
            && *k == key
        {
            return Ok(s.clone());
        }
        // Free the old tables first.
        *self.lock() = None;
        let loaded = load();
        *LOADING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let solver = Arc::new(loaded?);
        *self.lock() = Some((key, solver.clone()));
        Ok(solver)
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

/// Memory for a job to use, in bytes: at most `most`, and leaving some free for other
/// programs and the tables still to load.
pub fn spare_memory(most: usize) -> usize {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    (s.available_memory() as usize)
        .saturating_sub(5 << 29)
        .clamp(512 << 20, most)
}

/// Loads the tables of the solvers in use, in the background.
pub fn preload(settings: &SolverSettings) {
    let settings = settings.clone();
    std::thread::spawn(move || {
        // A search reports what goes wrong.
        if settings.fast {
            let _ = fast_solver(&settings);
        }
        if settings.optimal {
            let _ = optimal_solver(&settings);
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

fn table_name(name: &str) -> &str {
    if name.ends_with("-classes") {
        "the distance table"
    } else if name == "h1-ball" {
        "the two-phase table"
    } else {
        name
    }
}

fn on_table(e: TableEvent<'_>) {
    let text = if e.building {
        format!("Building {} (first time only)", table_name(e.name))
    } else {
        "Loading tables".to_owned()
    };
    *LOADING.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    repaint();
}

fn build_options() -> BuildOptions<'static> {
    BuildOptions {
        on_table: Some(&on_table),
        ..BuildOptions::default()
    }
}

fn fast_solver(settings: &SolverSettings) -> Result<Arc<FastSolver>, String> {
    let (folder, config) = (settings.folder(), settings.fast_config());
    FAST.get((folder.clone(), config), || {
        FastTables::load_with(&TableStore::new(folder), build_options(), config)
            .map(FastSolver::new)
            .map_err(|e| format!("Could not load the tables: {e}"))
    })
}

fn optimal_solver(settings: &SolverSettings) -> Result<Arc<OptimalSolver>, String> {
    let (folder, config) = (settings.folder(), settings.config());
    let key = (folder.clone(), config);
    OPTIMAL.get(key, || {
        OptimalTables::load_with(&TableStore::new(folder), build_options(), config)
            .map(OptimalSolver::new)
            .map_err(|e| format!("Could not load the tables: {e}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::{Base, Endpoint, Problem, after};
    use hypersolve_core::notation::parse_sequence;

    fn finish(p: &Problem, settings: &SolverSettings, limits: &Limits) -> Status {
        let search = Search::start(p.cube().unwrap(), settings, limits);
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
    #[ignore = "loads 1.3 GB of solver tables"]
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
        let p = Problem::shorten(&end("RU RU UF UB RU RU"));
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
        let mut from = Endpoint::default();
        from.set_base(Base::Random);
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

        // The distance table on disk, if it was built.
        let largest = SolverSettings {
            distances: Distances::Disk,
            ..on.clone()
        };
        if largest.config().frontier {
            let p = Problem {
                from: end("RU IF2 LB UO DF RB OU IR LF UB2 RO"),
                ..Problem::default()
            };
            let limits = Limits {
                wanted: 1,
                time: Some(60.0),
                ..limits
            };
            let a = finish(&p, &on, &limits);
            let b = finish(&p, &largest, &limits);
            assert!(a.complete && b.complete && a.upper() == b.upper(), "{b:?}");
        }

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
