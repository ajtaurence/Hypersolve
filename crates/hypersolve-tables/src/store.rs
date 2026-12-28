//! Where table files live, and loading them or building them on demand.

use std::path::{Path, PathBuf};

use hypersolve_core::Move;

use crate::ball::ExactBall;
use crate::cell_filter::CellFilter;
use crate::class_ball::ClassBall;
use crate::coord::Coordinate;
use crate::descent::DescentTable;
use crate::file::{FileError, fingerprint};
use crate::frontier::{self, Frontier, Progress};
use crate::h1_ball::H1Ball;
use crate::table::{BuildOptions, DepthTable, Encoding, build};

/// A directory of table files.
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
        if let Some(dir) = std::env::var_os("HYPERSOLVE_DATA_DIR") {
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

    fn path(&self, name: &str, fp: u64, encoding: Encoding) -> PathBuf {
        let enc = match encoding {
            Encoding::Mod3 => "mod3".to_owned(),
            Encoding::Nibble => "nibble".to_owned(),
            Encoding::Window { base } => format!("window{base}"),
        };
        self.dir.join(format!("{name}-{fp:016x}-{enc}.hstab"))
    }

    /// The distance table of `coord` under `moves`: loaded if a valid file exists,
    /// otherwise built and saved. `name` identifies the table (coordinate and move set).
    pub fn depth_table<C: Coordinate>(
        &self,
        name: &str,
        coord: &C,
        moves: &[Move],
        encoding: Encoding,
        options: BuildOptions<'_>,
    ) -> Result<DepthTable, FileError> {
        let fp = fingerprint(coord, moves);
        let path = self.path(name, fp, encoding);
        options.report(name, false);
        match DepthTable::load(&path, name, fp, self.verify) {
            Ok(t) if t.encoding() == encoding => return Ok(t),
            Ok(_) => {}
            Err(FileError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {} // stale or corrupt: rebuild below
        }
        options.report(name, true);
        let table = build(coord, moves, encoding, options);
        table.save(&path, name, fp)?;
        Ok(table)
    }
}

impl TableStore {
    /// The descent masks of `coord` under `moves`, derived from its exact `depth`
    /// table: loaded if a valid file exists, otherwise built and saved.
    pub fn descent_table<C: Coordinate + Sync>(
        &self,
        name: &str,
        coord: &C,
        moves: &[Move],
        depth: &DepthTable,
        options: BuildOptions<'_>,
    ) -> Result<DescentTable, FileError> {
        let fp = fingerprint(coord, moves);
        let file = format!("{name}-descent");
        options.report(&file, false);
        let path = self.dir.join(format!("{name}-{fp:016x}-descent.hstab"));
        if let Ok(t) = DescentTable::load(&path, name, fp, self.verify) {
            return Ok(t);
        }
        options.report(&file, true);
        let table = DescentTable::build(coord, moves, depth);
        table.save(&path, name, fp)?;
        Ok(table)
    }

    /// The exact ball of `radius` under `moves`: loaded if a valid file exists,
    /// otherwise built and saved.
    pub fn exact_ball(
        &self,
        name: &str,
        moves: &[Move],
        radius: u8,
        options: BuildOptions<'_>,
    ) -> Result<ExactBall, FileError> {
        let file = format!("{name}-r{radius}-ball");
        options.report(&file, false);
        let path = self.dir.join(format!("{name}-r{radius}-ball.hstab"));
        if let Ok(b) = ExactBall::load(&path, name, moves, self.verify)
            && b.radius() == radius
        {
            return Ok(b);
        }
        options.report(&file, true);
        let ball = ExactBall::build(moves, radius);
        ball.save(&path, name, moves)?;
        Ok(ball)
    }

    /// The symmetry-reduced ball of `radius` under all 92 moves: loaded if a valid
    /// file exists, otherwise built and saved.
    pub fn class_ball(
        &self,
        name: &str,
        radius: u8,
        options: BuildOptions<'_>,
    ) -> Result<ClassBall, FileError> {
        let file = format!("{name}-r{radius}-classes");
        options.report(&file, false);
        let path = self.dir.join(format!("{name}-r{radius}-classes.hstab"));
        if let Ok(b) = ClassBall::load(&path, name, self.verify)
            && b.radius() == radius
        {
            return Ok(b);
        }
        options.report(&file, true);
        let ball = ClassBall::build(radius);
        ball.save(&path, name)?;
        Ok(ball)
    }

    /// The filter of cells within `radius`, of `bytes`: loaded if a valid file exists, otherwise built
    /// and saved.
    pub fn cell_filter(
        &self,
        radius: u8,
        bytes: usize,
        options: BuildOptions<'_>,
    ) -> Result<CellFilter, FileError> {
        let file = format!("stm-r{radius}-cells-{}m", bytes >> 20);
        options.report(&file, false);
        let path = self.dir.join(format!("{file}.hstab"));
        if let Ok(f) = CellFilter::load(&path, radius, bytes, self.verify) {
            return Ok(f);
        }
        options.report(&file, true);
        let filter = CellFilter::build(radius, bytes);
        filter.save(&path)?;
        Ok(filter)
    }

    /// The states of H1 near solved: loaded if a valid file exists, otherwise built and
    /// saved.
    pub fn h1_ball(&self, options: BuildOptions<'_>) -> Result<H1Ball, FileError> {
        options.report("h1-ball", false);
        let path = self.dir.join("h1-ball.hstab");
        if let Ok(b) = H1Ball::load(&path, self.verify) {
            return Ok(b);
        }
        options.report("h1-ball", true);
        let ball = H1Ball::build();
        ball.save(&path)?;
        Ok(ball)
    }

    fn frontier_path(&self, radius: u8) -> PathBuf {
        self.dir.join(format!("stm-r{radius}-frontier.hstab"))
    }

    /// The sphere of `radius` on disk, if it was built. Its checksum is not verified:
    /// that would read the whole file.
    pub fn frontier(&self, radius: u8) -> Result<Frontier, FileError> {
        Frontier::load(&self.frontier_path(radius), false)
    }

    /// Whether the sphere of `radius` was built, by a version whose files still work.
    pub fn has_frontier(&self, radius: u8) -> bool {
        self.frontier(radius).is_ok()
    }

    /// Builds the sphere of `radius`; see [`Frontier::build`]. A file that no longer
    /// works is deleted first, to make room.
    pub fn build_frontier(
        &self,
        radius: u8,
        memory: usize,
        progress: Progress<'_>,
    ) -> Result<Frontier, FileError> {
        let path = self.frontier_path(radius);
        if let Err(FileError::Mismatch(_)) = Frontier::load(&path, false) {
            std::fs::remove_file(&path)?;
        }
        Frontier::build(&path, radius, memory, progress)
    }

    /// Deletes what a build of the sphere of `radius` left if its process was killed.
    pub fn clean_frontier(&self, radius: u8) {
        frontier::clean(&self.frontier_path(radius));
    }
}

impl Default for TableStore {
    fn default() -> Self {
        TableStore::new(TableStore::default_dir())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coord::IoSeparation;

    #[test]
    fn builds_then_loads_mapped() {
        let dir = std::env::temp_dir().join(format!("hstab-store-test-{}", std::process::id()));
        let store = TableStore::new(&dir);
        let moves: Vec<Move> = Move::all().collect();
        let events = std::sync::Mutex::new(Vec::new());
        let on_table = |e: crate::table::TableEvent<'_>| {
            events.lock().unwrap().push((e.name.to_owned(), e.building));
        };
        let options = BuildOptions {
            on_table: Some(&on_table),
            ..BuildOptions::default()
        };
        let io = |options| {
            store
                .depth_table("io", &IoSeparation, &moves, Encoding::Nibble, options)
                .unwrap()
        };
        let built = io(options);
        let loaded = io(options);
        assert_eq!(
            *events.lock().unwrap(),
            [("io", false), ("io", true), ("io", false)].map(|(n, b)| (n.to_owned(), b))
        );
        assert_eq!(built.words(), loaded.words());
        assert_eq!(built.layers(), loaded.layers());

        // A different move set must not reuse the file.
        let fewer = crate::coord::stabilizing_moves(&crate::coord::K4Orientation);
        let other = store
            .depth_table(
                "io",
                &IoSeparation,
                &fewer,
                Encoding::Nibble,
                BuildOptions::default(),
            )
            .unwrap();
        assert_ne!(other.layers(), built.layers());

        // A wrong fingerprint is rejected.
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(matches!(
            DepthTable::load(&path, "io", 1, true),
            Err(FileError::Mismatch(_))
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
