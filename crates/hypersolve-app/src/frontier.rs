//! Building the largest distance table, which takes minutes and stays on disk.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hypersolve::{FRONTIER_RADIUS, Stop};
use hypersolve_tables::file::FileError;
use hypersolve_tables::store::TableStore;

use crate::search;

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Building {
        /// From 0 to 1.
        done: f64,
        stop: Stop,
    },
    /// Built since the last look.
    Built,
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the build is doing.
pub fn peek() -> State {
    state().clone()
}

/// Whether a build finished since the last call.
pub fn take_built() -> bool {
    let mut s = state();
    let built = matches!(*s, State::Built);
    if built {
        *s = State::Idle;
    }
    built
}

/// Whether the table in `folder` can be used.
pub fn is_built(folder: &Path) -> bool {
    TableStore::new(folder).has_frontier(FRONTIER_RADIUS)
}

/// Builds the table in the background, unless a build is running.
pub fn start(folder: PathBuf) {
    let mut s = state();
    if matches!(*s, State::Building { .. }) {
        return;
    }
    let stop = Stop::new();
    *s = State::Building {
        done: 0.0,
        stop: stop.clone(),
    };
    drop(s);
    std::thread::spawn(move || {
        let progress = |done: f64| {
            if let State::Building { done: d, .. } = &mut *state() {
                *d = done.max(*d);
            }
            !stop.is_stopped()
        };
        let memory = search::spare_memory(8 << 30);
        let store = TableStore::new(folder);
        let result = catch_unwind(AssertUnwindSafe(|| {
            store.build_frontier(FRONTIER_RADIUS, memory, &progress)
        }));
        *state() = match result {
            Ok(Ok(_)) => State::Built,
            Ok(Err(FileError::Canceled)) => State::Idle,
            Ok(Err(e)) => State::Failed(e.to_string()),
            Err(_) => State::Failed("the build crashed".to_owned()),
        };
        search::repaint();
    });
}

/// Deletes what a build left in `folder` if the app was closed during it.
pub fn clean(folder: PathBuf) {
    std::thread::spawn(move || TableStore::new(folder).clean_frontier(FRONTIER_RADIUS));
}

/// Free space on the disk that holds `folder`, if known. Looked up every few seconds.
pub fn free_space(folder: &Path) -> Option<u64> {
    static LAST: Mutex<Option<(Instant, PathBuf, Option<u64>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, f, space)) = &*last
        && at.elapsed() < Duration::from_secs(3)
        && f == folder
    {
        return *space;
    }
    let path = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
    // The folder itself may be a link, or not exist yet.
    let path = path
        .ancestors()
        .find_map(|p| p.canonicalize().ok())
        .unwrap_or(path);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let space = disks
        .iter()
        .filter(|d| path.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())
        .map(sysinfo::Disk::available_space);
    *last = Some((Instant::now(), folder.to_owned(), space));
    space
}
