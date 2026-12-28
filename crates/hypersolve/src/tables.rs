//! The tables the fast solver uses, loaded from (or built into) a [`TableStore`].

use hypersolve_core::Move;
use hypersolve_tables::coord::{Coordinate, K4Orientation};
use hypersolve_tables::descent::DescentTable;
use hypersolve_tables::file::FileError;
use hypersolve_tables::h1_ball::H1Ball;
use hypersolve_tables::near::NearTable;
use hypersolve_tables::store::TableStore;
use hypersolve_tables::subgroup::{
    HiKiQuotient, KiIPieces, KiOPermITwist, KiPermutation, h1_moves, ki_moves,
};
use hypersolve_tables::table::{BuildOptions, DepthTable, Encoding};

/// Which tables to load, trading memory for shorter solutions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FastConfig {
    /// Also search in two phases, with [`FastTables::h1_ball`] (1.1 GB): solutions are
    /// about 1.6 moves shorter after a second.
    pub two_phase: bool,
    /// Copy the tables into memory (in huge pages, which are faster to probe).
    /// Otherwise they stay mapped from disk, in memory the OS can take back.
    pub resident: bool,
}

impl Default for FastConfig {
    fn default() -> Self {
        FastConfig {
            two_phase: true,
            resident: true,
        }
    }
}

/// Phase tables for the three-phase solver `G → H1 → KI → solved`, about 494 MB, and
/// for the two-phase search `G → H1 → solved`, 1.1 GB.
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
    /// The entries of `ki_o_it` within [`NEAR_LIMIT`] (29,140 entries, 512 KB), keyed by `KiOPermITwist::key_with`, for
    /// the phase-3 root check: it fits in L2, and nearly every probe is a rejection.
    pub ki_o_it_near: NearTable,
    /// The states of H1 near solved, for the two-phase search
    /// ([`FastConfig::two_phase`]).
    pub h1_ball: Option<H1Ball>,
}

/// Distances kept in [`FastTables::ki_o_it_near`]. Phase-3 roots have budgets of at
/// most 7 for 99.6% of probes.
pub const NEAR_LIMIT: u8 = 7;

impl FastTables {
    /// Loads the tables from `store`, building and saving any that are missing.
    pub fn load(store: &TableStore, options: BuildOptions<'_>) -> Result<FastTables, FileError> {
        FastTables::load_with(store, options, FastConfig::default())
    }

    /// Like [`FastTables::load`], with a choice of tables.
    pub fn load_with(
        store: &TableStore,
        options: BuildOptions<'_>,
        config: FastConfig,
    ) -> Result<FastTables, FileError> {
        let all: Vec<Move> = Move::all().collect();
        let (h1, ki) = (h1_moves(), ki_moves());
        let o = || options;
        let h1_ki = store.depth_table("h1-ki", &HiKiQuotient, &h1, Encoding::Nibble, o())?;
        let ki_o_it = store.depth_table("ki-o-it", &KiOPermITwist, &ki, Encoding::Nibble, o())?;
        let mut t = FastTables {
            k4: store.depth_table("k4", &K4Orientation, &all, Encoding::Mod3, o())?,
            h1_ki_descent: store.descent_table("h1-ki", &HiKiQuotient, &h1, &h1_ki, o())?,
            h1_ki,
            ki_perm: store.depth_table("ki-perm", &KiPermutation, &ki, Encoding::Nibble, o())?,
            ki_i: store.depth_table("ki-i", &KiIPieces, &ki, Encoding::Nibble, o())?,
            ki_o_it_near: NearTable::new(&ki_o_it, NEAR_LIMIT, |r| {
                let c = KiOPermITwist.unrank(r);
                KiOPermITwist.key_with(hypersolve_core::kernels::Scalar, &c)
            }),
            ki_o_it,
            h1_ball: if config.two_phase {
                Some(store.h1_ball(o())?)
            } else {
                None
            },
        };
        // Hot tables of random probes: copy them out of the page cache into huge pages.
        // The three phases read the K4 table for only 0.1% of nodes, so without the
        // two-phase search it stays mapped.
        if config.resident {
            if let Some(ball) = &mut t.h1_ball {
                ball.make_resident();
                t.k4.make_resident();
            }
            t.h1_ki.make_resident();
            t.h1_ki_descent.make_resident();
            for x in [&mut t.ki_perm, &mut t.ki_i, &mut t.ki_o_it] {
                x.make_resident();
            }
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
            + self.ki_o_it_near.bytes()
            + self.h1_ball.as_ref().map_or(0, |_| H1Ball::table_bytes())
    }
}
