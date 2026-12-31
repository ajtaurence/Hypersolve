//! Descent masks: for each coordinate value, the moves that bring its distance one
//! step closer to the goal.
//!
//! An IDA* node with no slack (moves left equal to its exact distance) can only
//! continue through such moves. One mask lookup then replaces applying, ranking and
//! looking up every child, of which only a few survive.

use std::sync::atomic::{AtomicU64, Ordering};

use hypersolve_core::Move;

use crate::coord::Coordinate;
use crate::file::{FileError, Kind, N_PARAMS};
use crate::parallel::share_evenly;
use crate::table::{DepthTable, Encoding, Words};

/// One `u64` per coordinate value; bit `j` is set if `moves[j]` lowers the distance.
pub struct DescentTable {
    masks: Words,
    len: usize,
}

impl std::fmt::Debug for DescentTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DescentTable")
            .field("len", &self.len)
            .finish()
    }
}

impl DescentTable {
    /// Builds the masks from an exact `depth` table of `coord` under the same `moves`
    /// (at most 64).
    pub fn build<C: Coordinate + Sync>(
        coord: &C,
        moves: &[Move],
        depth: &DepthTable,
        threads: usize,
    ) -> Self {
        assert!(moves.len() <= 64, "at most 64 moves");
        assert!(
            depth.encoding() == Encoding::Nibble && !depth.is_capped(),
            "descent masks need exact distances"
        );
        let n = coord.size() as usize;
        let mut masks = vec![0; n].into_boxed_slice();
        let filling = AtomicU64::from_mut_slice(&mut masks);
        share_evenly(n, threads, |chunks| {
            for i in chunks.flatten() {
                let d = depth.get(i as u64);
                if d == 0 {
                    continue;
                }
                let c = coord.unrank(i as u64);
                let closer = |m: Move| depth.get(coord.rank(&c.apply(m))) + 1 == d;
                let moves = moves.iter().enumerate();
                let mask = moves.fold(0, |a, (j, &m)| a | u64::from(closer(m)) << j);
                filling[i].store(mask, Ordering::Relaxed);
            }
        });
        DescentTable {
            masks: Words::Owned(masks),
            len: n,
        }
    }

    /// Copies the masks out of their file into memory backed by transparent huge
    /// pages where available. The mapped file uses 4 KiB pages, so random probes miss
    /// the TLB too.
    pub fn make_resident(&mut self) {
        self.masks = self.masks.resident();
    }

    /// The masks as a slice.
    #[inline(always)]
    pub fn masks(&self) -> &[u64] {
        self.masks.as_slice()
    }

    /// Saves to `path`, tagged with `name` and `fingerprint` (as for depth tables).
    pub fn save(
        &self,
        path: &std::path::Path,
        name: &str,
        fingerprint: u64,
    ) -> std::io::Result<()> {
        let params = [self.len as u64];
        self.masks
            .save(path, Kind::DescentTable, name, fingerprint, params)
    }

    /// Opens a file written by [`DescentTable::save`], memory-mapped.
    pub fn load(
        path: &std::path::Path,
        name: &str,
        fingerprint: u64,
        verify: bool,
    ) -> Result<DescentTable, FileError> {
        let len = |p: &[u64; N_PARAMS]| Ok(p[0] as usize);
        let (masks, p) = Words::load(path, Kind::DescentTable, name, fingerprint, verify, len)?;
        let len = p[0] as usize;
        Ok(DescentTable { masks, len })
    }

    /// The descent mask of coordinate value `i`.
    #[inline(always)]
    pub fn get(&self, i: u64) -> u64 {
        self.masks()[i as usize]
    }

    /// Bytes of mask data.
    pub fn bytes(&self) -> usize {
        self.len * 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coord::IoSeparation;
    use crate::table::{BuildOptions, build};

    #[test]
    fn masks_list_exactly_the_descending_moves() {
        let moves: Vec<Move> = crate::subgroup::h1_moves();
        let depth = build(
            &IoSeparation,
            &moves,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        let descent = DescentTable::build(&IoSeparation, &moves, &depth, 4);
        for i in (0..IoSeparation.size()).step_by(97) {
            let d = depth.get(i);
            let c = IoSeparation.unrank(i);
            let expected = moves.iter().enumerate().fold(0u64, |a, (j, &m)| {
                let down = depth.get(IoSeparation.rank(&c.apply(m))) + 1 == d;
                a | u64::from(down) << j
            });
            assert_eq!(descent.get(i), expected, "coordinate {i}");
            // Every state off the goal has a way down.
            assert_eq!(d == 0, expected == 0);
        }
    }

    #[test]
    fn saves_and_loads() {
        let moves: Vec<Move> = crate::subgroup::h1_moves();
        let depth = build(
            &IoSeparation,
            &moves,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        let mut descent = DescentTable::build(&IoSeparation, &moves, &depth, 4);
        let path = std::env::temp_dir().join(format!("hs-descent-{}.hstab", std::process::id()));
        descent.save(&path, "io", 7).unwrap();
        let loaded = DescentTable::load(&path, "io", 7, true).unwrap();
        assert_eq!(loaded.masks(), descent.masks());
        assert!(DescentTable::load(&path, "io", 8, true).is_err());
        std::fs::remove_file(&path).unwrap();
        let before = descent.masks().to_vec();
        descent.make_resident();
        assert_eq!(descent.masks(), &before[..]);
    }
}
