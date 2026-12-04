//! The tables the fast solver uses, loaded from (or built into) a [`TableStore`].

use hypersolve_core::Move;
use hypersolve_tables::coord::K4Orientation;
use hypersolve_tables::descent::DescentTable;
use hypersolve_tables::file::FileError;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::subgroup::{
    HiKiQuotient, KiIPieces, KiOPermITwist, KiPermutation, h1_moves, ki_moves,
};
use hypersolve_tables::table::{BuildOptions, DepthTable, Encoding};

/// Phase tables for the three-phase solver `G → H1 → KI → solved`, about 470 MB.
#[derive(Debug)]
pub struct FastTables {
    /// Phase 1: distance to H1 (K4 coordinate, 92 moves, Mod3, 256 MB).
    pub k4: DepthTable,
    /// Phase 2: distance from an H1 state to KI (44 moves, Nibble, 7 MB).
    pub h1_ki: DepthTable,
    /// Phase 2: per H1/KI coordinate, the `h1_moves()` that bring it one step closer
    /// to KI (112 MB).
    pub h1_ki_descent: DescentTable,
    /// Phase 3 bounds inside KI (28 moves, capped Nibble).
    pub ki_perm: DepthTable,
    pub ki_i: DepthTable,
    pub ki_o_it: DepthTable,
}

impl FastTables {
    /// Loads the tables from `store`, building and saving any that are missing.
    pub fn load(store: &TableStore, options: BuildOptions<'_>) -> Result<FastTables, FileError> {
        let all: Vec<Move> = Move::all().collect();
        let (h1, ki) = (h1_moves(), ki_moves());
        let o = || options;
        let h1_ki = store.depth_table("h1-ki", &HiKiQuotient, &h1, Encoding::Nibble, o())?;
        let mut t = FastTables {
            k4: store.depth_table("k4", &K4Orientation, &all, Encoding::Mod3, o())?,
            h1_ki_descent: store.descent_table("h1-ki", &HiKiQuotient, &h1, &h1_ki)?,
            h1_ki,
            ki_perm: store.depth_table("ki-perm", &KiPermutation, &ki, Encoding::Nibble, o())?,
            ki_i: store.depth_table("ki-i", &KiIPieces, &ki, Encoding::Nibble, o())?,
            ki_o_it: store.depth_table("ki-o-it", &KiOPermITwist, &ki, Encoding::Nibble, o())?,
        };
        // Hot tables of random probes: copy them out of the page cache into huge pages.
        // The K4 table is probed only in phase 1 (0.1% of nodes) and stays mapped.
        t.h1_ki.make_resident();
        t.h1_ki_descent.make_resident();
        for x in [&mut t.ki_perm, &mut t.ki_i, &mut t.ki_o_it] {
            x.make_resident();
        }
        Ok(t)
    }

    /// Bytes of table data.
    pub fn bytes(&self) -> usize {
        [
            &self.k4,
            &self.h1_ki,
            &self.ki_perm,
            &self.ki_i,
            &self.ki_o_it,
        ]
        .iter()
        .map(|t| t.bytes())
        .sum::<usize>()
            + self.h1_ki_descent.bytes()
    }
}
