//! Where table files live, and loading them or building them on demand.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use hypersolve_core::Move;

use crate::ball::ExactBall;
use crate::cell_filter::CellFilter;
use crate::class_ball::ClassBall;
use crate::coord::Coordinate;
use crate::descent::DescentTable;
use crate::file::{FileError, fingerprint, remove_temporary};
use crate::h1_ball::H1Ball;
use crate::table::{BuildOptions, DepthTable, Encoding, TableStage, build};

/// A directory of table files.
///
/// Its methods load a table if a valid file exists, and otherwise build and save it. They
/// always return one: a file that can't be read is built again, and if it can't be saved
/// either then [`BuildOptions::on_table`] is told ([`TableStage::NotSaved`]).
#[derive(Clone, Debug)]
pub struct TableStore {
    dir: PathBuf,
    /// Verify payload checksums when loading.
    pub verify: bool,
}

impl TableStore {
    pub fn new(dir: impl Into<PathBuf>) -> TableStore {
        TableStore {
            dir: dir.into(),
            verify: true,
        }
    }

    /// `$HYPERSOLVE_DATA_DIR`, else the platform's local data directory
    /// (e.g. `~/.local/share/hypersolve`), else `./hypersolve-data`.
    pub fn default_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("HYPERSOLVE_DATA_DIR").filter(|d| !d.is_empty()) {
            return dir.into();
        }
        dirs::data_local_dir().map_or_else(
            || PathBuf::from("hypersolve-data"),
            |d| d.join("hypersolve"),
        )
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The table in `file` (without its extension), loaded if a valid one exists, or
    /// else built and saved. `name` is what to call it in events.
    ///
    /// One table is built at a time in a folder: another process or thread that needs it
    /// waits, and then loads it.
    fn load_or_build<T>(
        &self,
        name: &str,
        file: &str,
        options: BuildOptions<'_>,
        load: impl Fn(&Path) -> Result<T, FileError>,
        build: impl FnOnce() -> T,
        save: impl FnOnce(&T, &Path) -> io::Result<()>,
    ) -> T {
        let path = self.dir.join(format!("{file}.hstab"));
        options.report(name, TableStage::Loading);
        if let Ok(t) = load(&path) {
            return t;
        }
        let lock = self.lock(|| options.report(name, TableStage::Waiting));
        if lock.is_some() {
            if let Ok(t) = load(&path) {
                return t;
            }
            // Nobody else is writing, so these are left from a crash.
            remove_temporary(&self.dir);
        }
        options.report(name, TableStage::Building);
        let table = build();
        if let Err(e) = save(&table, &path) {
            options.report(name, TableStage::NotSaved(&e));
        }
        table
    }

    /// Takes the folder's lock, which lasts until the file is dropped, calling `waiting` if
    /// someone else has it. `None` if there can't be one, as in a folder that is read-only.
    fn lock(&self, waiting: impl FnOnce()) -> Option<File> {
        std::fs::create_dir_all(&self.dir).ok()?;
        let path = self.dir.join("building.lock");
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            // It may belong to someone else who shares the folder.
            .or_else(|_| File::open(&path))
            .ok()?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                waiting();
                file.lock().ok()?;
            }
            Err(TryLockError::Error(_)) => return None,
        }
        Some(file)
    }

    /// The distance table of `coord` under `moves`. `name` identifies the table (coordinate
    /// and move set).
    pub fn depth_table<C: Coordinate>(
        &self,
        name: &str,
        coord: &C,
        moves: &[Move],
        encoding: Encoding,
        options: BuildOptions<'_>,
    ) -> DepthTable {
        let fp = fingerprint(coord, moves);
        let kind = match encoding {
            Encoding::Mod3 => "mod3",
            Encoding::Nibble => "nibble",
        };
        self.load_or_build(
            name,
            &format!("{name}-{fp:016x}-{kind}"),
            options,
            |path| match DepthTable::load(path, name, fp, self.verify)? {
                t if t.encoding() == encoding => Ok(t),
                _ => Err(FileError::Mismatch("another encoding".to_owned())),
            },
            || build(coord, moves, encoding, options),
            |t, path| t.save(path, name, fp),
        )
    }

    /// The descent masks of `coord` under `moves`, derived from its exact `depth` table.
    pub fn descent_table<C: Coordinate + Sync>(
        &self,
        name: &str,
        coord: &C,
        moves: &[Move],
        depth: &DepthTable,
        options: BuildOptions<'_>,
    ) -> DescentTable {
        let fp = fingerprint(coord, moves);
        self.load_or_build(
            &format!("{name}-descent"),
            &format!("{name}-{fp:016x}-descent"),
            options,
            |path| DescentTable::load(path, name, fp, self.verify),
            || DescentTable::build(coord, moves, depth, options.threads),
            |t, path| t.save(path, name, fp),
        )
    }

    /// The exact ball of `radius` under `moves`.
    pub fn exact_ball(
        &self,
        name: &str,
        moves: &[Move],
        radius: u8,
        options: BuildOptions<'_>,
    ) -> ExactBall {
        let file = format!("{name}-r{radius}-ball");
        self.load_or_build(
            &file,
            &file,
            options,
            |path| match ExactBall::load(path, name, moves, self.verify)? {
                b if b.radius() == radius => Ok(b),
                _ => Err(FileError::Mismatch("another radius".to_owned())),
            },
            || ExactBall::build(moves, radius),
            |b, path| b.save(path, name, moves),
        )
    }

    /// The symmetry-reduced ball of `radius` under all 92 moves.
    pub fn class_ball(&self, name: &str, radius: u8, options: BuildOptions<'_>) -> ClassBall {
        let file = format!("{name}-r{radius}-classes");
        self.load_or_build(
            &file,
            &file,
            options,
            |path| match ClassBall::load(path, name, self.verify)? {
                b if b.radius() == radius => Ok(b),
                _ => Err(FileError::Mismatch("another radius".to_owned())),
            },
            || ClassBall::build(radius, options.threads),
            |b, path| b.save(path, name),
        )
    }

    /// The filter of cells within `radius`, of `bytes`.
    pub fn cell_filter(&self, radius: u8, bytes: usize, options: BuildOptions<'_>) -> CellFilter {
        let file = format!("stm-r{radius}-cells-{}m", bytes >> 20);
        self.load_or_build(
            &file,
            &file,
            options,
            |path| CellFilter::load(path, radius, bytes, self.verify),
            || CellFilter::build(radius, bytes, options.threads),
            |f, path| f.save(path),
        )
    }

    /// The states of H1 near solved.
    pub fn h1_ball(&self, options: BuildOptions<'_>) -> H1Ball {
        self.load_or_build(
            "h1-ball",
            "h1-ball",
            options,
            |path| H1Ball::load(path, self.verify),
            || H1Ball::build(options.threads),
            |b, path| b.save(path),
        )
    }
}

impl Default for TableStore {
    fn default() -> Self {
        TableStore::new(TableStore::default_dir())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::coord::IoSeparation;

    #[test]
    fn builds_then_loads_mapped() {
        let dir = std::env::temp_dir().join(format!("hstab-store-test-{}", std::process::id()));
        let store = TableStore::new(&dir);
        let moves: Vec<Move> = Move::all().collect();
        let events = Mutex::new(Vec::new());
        let on_table = |e: crate::table::TableEvent<'_>| {
            let stage = match e.stage {
                TableStage::Loading => "loading",
                TableStage::Waiting => "waiting",
                TableStage::Building => "building",
                TableStage::NotSaved(_) => "not saved",
            };
            events.lock().unwrap().push((e.name.to_owned(), stage));
        };
        let options = BuildOptions {
            on_table: Some(&on_table),
            ..BuildOptions::default()
        };
        let io =
            |options| store.depth_table("io", &IoSeparation, &moves, Encoding::Nibble, options);
        let built = io(options);
        let loaded = io(options);
        assert_eq!(
            *events.lock().unwrap(),
            ["loading", "building", "loading"].map(|s| ("io".to_owned(), s))
        );
        assert_eq!(built.words(), loaded.words());
        assert_eq!(built.layers(), loaded.layers());

        // A different move set must not reuse the file.
        let fewer = crate::coord::stabilizing_moves(&crate::coord::K4Orientation);
        let other = store.depth_table(
            "io",
            &IoSeparation,
            &fewer,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        assert_ne!(other.layers(), built.layers());

        // A wrong fingerprint is rejected.
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|x| x == "hstab"))
            .unwrap();
        assert!(matches!(
            DepthTable::load(&path, "io", 1, true),
            Err(FileError::Mismatch(_))
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Runs `f` with a store in a new folder, and the stages it reported.
    fn with_store(name: &str, f: impl FnOnce(&TableStore, BuildOptions<'_>, &Mutex<Vec<String>>)) {
        let dir = std::env::temp_dir().join(format!("hstab-{name}-{}", std::process::id()));
        let stages = Mutex::new(Vec::new());
        let on_table = |e: crate::table::TableEvent<'_>| {
            let stage = format!("{:?}", e.stage);
            let word = stage.split('(').next().unwrap().to_owned();
            stages.lock().unwrap().push(word);
        };
        let options = BuildOptions {
            on_table: Some(&on_table),
            ..BuildOptions::default()
        };
        f(&TableStore::new(&dir), options, &stages);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_table_that_cannot_be_saved_is_still_returned() {
        with_store("unsaved", |store, options, stages| {
            // A file where the folder should be.
            std::fs::write(store.dir(), "in the way").unwrap();
            let ball = store.class_ball("stm", 2, options);
            assert_eq!(ball.radius(), 2);
            assert_eq!(*stages.lock().unwrap(), ["Loading", "Building", "NotSaved"]);
            std::fs::remove_file(store.dir()).unwrap();
        });
    }

    #[test]
    fn threads_that_need_the_same_table_build_it_once() {
        with_store("threads", |store, options, stages| {
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| assert_eq!(store.class_ball("stm", 2, options).radius(), 2));
                }
            });
            let stages = stages.lock().unwrap();
            assert_eq!(stages.iter().filter(|s| *s == "Building").count(), 1);
        });
    }

    #[test]
    fn damaged_and_unfinished_files_are_replaced() {
        with_store("damaged", |store, options, stages| {
            store.class_ball("stm", 2, options);
            let path = store.dir().join("stm-r2-classes.hstab");
            let good = std::fs::read(&path).unwrap();
            let mut bad = good.clone();
            *bad.last_mut().unwrap() ^= 1;
            std::fs::write(&path, bad).unwrap();
            // Of any table, but nothing else.
            let left = store.dir().join("old-table.tmp123-0");
            let other = store.dir().join("notes.tmp1");
            std::fs::write(&left, &good[..good.len() / 2]).unwrap();
            std::fs::write(&other, "someone else's").unwrap();
            stages.lock().unwrap().clear();
            store.class_ball("stm", 2, options);
            assert_eq!(*stages.lock().unwrap(), ["Loading", "Building"]);
            assert_eq!(std::fs::read(&path).unwrap(), good);
            assert!(!left.exists() && other.exists());
        });
    }
}
