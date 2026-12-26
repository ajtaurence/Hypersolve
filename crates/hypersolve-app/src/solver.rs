//! Solve nodes' searches, run in the background, and the solver tables they share.
//!
//! Graph evaluation happens every frame and must not wait, so a Solve node's output
//! comes from here: [`poll`] starts a search for the node's state and settings (or
//! restarts it when either changes) and returns what it has found so far. Each
//! search runs on its own thread and asks egui to repaint as results arrive.
//!
//! The tables are loaded (or built, the first time) once per run, on first use:
//! the fast solver's about 0.5 GB, the optimal solver's about 0.8 GB.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use egui_snarl::NodeId;
use hypersolve::{
    FastOptions, FastSolver, FastTables, OptimalOptions, OptimalSolver, OptimalTables, Stop,
};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::{BuildOptions, TableEvent};
use serde::{Deserialize, Serialize};

/// Which solver a Solve node uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SolveMode {
    /// Short solutions quickly, improving while time allows.
    Fast,
    /// The shortest solutions, proven so.
    Optimal,
}

/// The settings that decide a search (changing one restarts it).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolveSettings {
    pub mode: SolveMode,
    /// Stop after this many seconds (keeping what was found); `None` for no limit.
    pub time_limit: Option<f32>,
    /// For Optimal: how many of the shortest solutions to find.
    pub count: usize,
}

impl Default for SolveSettings {
    fn default() -> Self {
        SolveSettings {
            mode: SolveMode::Fast,
            time_limit: Some(2.0),
            count: 1,
        }
    }
}

/// Where a search is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for its tables, which are loading (or being built).
    Loading,
    Running,
    /// Ended by its limits or by finishing.
    Done,
    /// Ended by Stop.
    Stopped,
    Failed(String),
}

/// What a search has found so far.
#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    /// Solutions found, shortest first.
    pub solutions: Vec<Vec<Move>>,
    /// A proven lower bound on the distance (Optimal only).
    pub lower: Option<usize>,
    /// Whether the solutions are proven to be the shortest.
    pub proven: bool,
    started: Instant,
    ended: Option<Instant>,
}

impl Status {
    fn new() -> Status {
        Status {
            phase: Phase::Loading,
            solutions: Vec::new(),
            lower: None,
            proven: false,
            started: Instant::now(),
            ended: None,
        }
    }

    /// Time spent searching (not loading).
    pub fn elapsed(&self) -> Duration {
        match self.phase {
            Phase::Loading => Duration::ZERO,
            _ => self.ended.unwrap_or_else(Instant::now) - self.started,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Loading | Phase::Running)
    }

    /// Why there is no solution yet, for the node's output.
    pub fn waiting(&self) -> String {
        match &self.phase {
            Phase::Loading => format!("loading solver tables ({})", loading()),
            Phase::Running => format!("solving… ({:.0} s)", self.elapsed().as_secs_f32()),
            Phase::Done => "no solution found in time".to_owned(),
            Phase::Stopped => "stopped before finding a solution".to_owned(),
            Phase::Failed(e) => e.clone(),
        }
    }
}

struct Job {
    cube: Cube,
    settings: SolveSettings,
    status: Arc<Mutex<Status>>,
    stop: Stop,
}

fn jobs() -> std::sync::MutexGuard<'static, HashMap<NodeId, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<NodeId, Job>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

static CONTEXT: OnceLock<egui::Context> = OnceLock::new();

/// Lets searches repaint the window when they find something.
pub fn set_context(ctx: &egui::Context) {
    let _ = CONTEXT.set(ctx.clone());
}

fn repaint() {
    if let Some(ctx) = CONTEXT.get() {
        ctx.request_repaint();
    }
}

fn update(status: &Mutex<Status>, f: impl FnOnce(&mut Status)) {
    f(&mut status.lock().unwrap_or_else(|e| e.into_inner()));
    repaint();
}

/// `node`'s search for `cube` with `settings`: started if there is none, restarted
/// if it was for something else. Returns what it has found so far.
pub fn poll(node: NodeId, cube: Cube, settings: SolveSettings) -> Status {
    let mut jobs = jobs();
    let current = jobs
        .get(&node)
        .is_some_and(|j| j.cube == cube && j.settings == settings);
    if !current {
        if let Some(old) = jobs.remove(&node) {
            old.stop.stop();
        }
        let status = Arc::new(Mutex::new(Status::new()));
        let stop = Stop::new();
        let (s, st) = (status.clone(), stop.clone());
        std::thread::spawn(move || run(cube, settings, &s, &st));
        jobs.insert(
            node,
            Job {
                cube,
                settings,
                status,
                stop,
            },
        );
    }
    let status = jobs[&node].status.lock().unwrap_or_else(|e| e.into_inner());
    status.clone()
}

/// `node`'s search's status, if it has one.
pub fn status(node: NodeId) -> Option<Status> {
    let jobs = jobs();
    let job = jobs.get(&node)?;
    let status = job.status.lock().unwrap_or_else(|e| e.into_inner());
    Some(status.clone())
}

/// Stops `node`'s search, keeping what it found.
pub fn stop(node: NodeId) {
    if let Some(j) = jobs().get(&node) {
        j.stop.stop();
    }
}

/// Forgets `node`'s search, so the next [`poll`] starts it again.
pub fn restart(node: NodeId) {
    if let Some(j) = jobs().remove(&node) {
        j.stop.stop();
    }
}

/// Stops and forgets the searches of nodes that `keep` rejects (removed nodes).
pub fn retain(keep: impl Fn(NodeId) -> bool) {
    jobs().retain(|&n, j| {
        let k = keep(n);
        if !k {
            j.stop.stop();
        }
        k
    });
}

fn run(cube: Cube, settings: SolveSettings, status: &Arc<Mutex<Status>>, stop: &Stop) {
    let time_limit = settings
        .time_limit
        .map(|s| Duration::from_secs_f32(s.max(0.05)));
    let start = |s: &mut Status| {
        s.phase = Phase::Running;
        s.started = Instant::now();
    };
    let result = match settings.mode {
        SolveMode::Fast => fast_solver().map(|solver| {
            update(status, start);
            let options = FastOptions {
                time_limit,
                stop: Some(stop.clone()),
                ..FastOptions::default()
            };
            let found = status.clone();
            solver.solve_with(&cube, &options, &mut |m| {
                // Each is strictly shorter than the last.
                update(&found, |s| s.solutions.insert(0, m.to_vec()));
            });
        }),
        SolveMode::Optimal => optimal_solver().map(|solver| {
            update(status, start);
            let options = OptimalOptions {
                max_solutions: settings.count.max(1),
                time_limit,
                stop: Some(stop.clone()),
                ..OptimalOptions::default()
            };
            let found = status.clone();
            let r = solver.solve_with_progress(
                &cube,
                &options,
                // In order of length.
                &mut |m| update(&found, |s| s.solutions.push(m.to_vec())),
                &mut |d| update(status, |s| s.lower = Some(d)),
            );
            update(status, |s| {
                s.lower = Some(r.lower_bound);
                s.proven = r.finished && !s.solutions.is_empty();
            });
        }),
    };
    update(status, |s| {
        s.ended = Some(Instant::now());
        s.phase = match result {
            Err(e) => Phase::Failed(e),
            Ok(()) if stop.is_stopped() => Phase::Stopped,
            Ok(()) => Phase::Done,
        };
    });
}

/// The table being loaded or built now, for the status line.
fn loading() -> String {
    LOADING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| "waiting".to_owned())
}

static LOADING: Mutex<Option<String>> = Mutex::new(None);

fn on_table(e: TableEvent<'_>) {
    let verb = if e.building {
        "building, which takes a while the first time"
    } else {
        "reading"
    };
    *LOADING.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{verb} {}", e.name));
    repaint();
}

fn build_options() -> BuildOptions<'static> {
    BuildOptions {
        on_table: Some(&on_table),
        ..BuildOptions::default()
    }
}

/// The fast solver, loading its tables on first use (other callers wait).
fn fast_solver() -> Result<Arc<FastSolver>, String> {
    static FAST: OnceLock<Result<Arc<FastSolver>, String>> = OnceLock::new();
    FAST.get_or_init(|| {
        let store = TableStore::new(TableStore::default_dir());
        FastTables::load(&store, build_options())
            .map(|t| Arc::new(FastSolver::new(t)))
            .map_err(|e| format!("could not load the fast solver's tables: {e}"))
    })
    .clone()
}

/// The optimal solver, loading its tables on first use (other callers wait).
fn optimal_solver() -> Result<Arc<OptimalSolver>, String> {
    static OPTIMAL: OnceLock<Result<Arc<OptimalSolver>, String>> = OnceLock::new();
    OPTIMAL
        .get_or_init(|| {
            let store = TableStore::new(TableStore::default_dir());
            OptimalTables::load(&store, build_options())
                .map(|t| Arc::new(OptimalSolver::new(t)))
                .map_err(|e| format!("could not load the optimal solver's tables: {e}"))
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::Twist;
    use hypersolve_core::oracle::Oracle;

    /// Needs the solver tables (built on first run): `cargo test -- --ignored`.
    #[test]
    #[ignore = "loads 0.5 GB of solver tables"]
    fn a_fast_solve_solves_the_held_puzzle() {
        let twists: Vec<Twist> =
            hypersolve_core::notation::parse_sequence("RU {1-2}UF LF2 OB IUF RO' {1-2}RU").unwrap();
        let mut o = Oracle::SOLVED;
        for &t in &twists {
            o.twist(t);
        }
        let node = NodeId(9999);
        let settings = SolveSettings {
            time_limit: Some(0.5),
            ..SolveSettings::default()
        };
        let status = loop {
            let s = poll(node, o.to_cube(), settings);
            if !s.is_running() {
                break s;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(status.phase, Phase::Done);
        // The physical twists, in the held frame, solve the held puzzle.
        let frame = o.pieces[15];
        for m in &status.solutions[0] {
            o.twist(m.twist().conjugated(frame));
        }
        assert!(o.is_solved());
    }
}
