//! Where table files live, and loading them or building them on demand.

use std::path::{Path, PathBuf};

use hypersolve_core::Move;

use crate::coord::Coordinate;
use crate::file::{FileError, fingerprint};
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
            Encoding::Mod3 => "mod3",
            Encoding::Nibble => "nibble",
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
        match DepthTable::load(&path, name, fp, self.verify) {
            Ok(t) if t.encoding() == encoding => return Ok(t),
            Ok(_) => {}
            Err(FileError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {} // stale or corrupt: rebuild below
        }
        let table = build(coord, moves, encoding, options);
        table.save(&path, name, fp)?;
        Ok(table)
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
        let built = store
            .depth_table(
                "io",
                &IoSeparation,
                &moves,
                Encoding::Nibble,
                BuildOptions::default(),
            )
            .unwrap();
        let loaded = store
            .depth_table(
                "io",
                &IoSeparation,
                &moves,
                Encoding::Nibble,
                BuildOptions::default(),
            )
            .unwrap();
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
