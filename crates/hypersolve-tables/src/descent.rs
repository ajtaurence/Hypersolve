//! Descent masks: for each coordinate value, the moves that bring its distance one
//! step closer to the goal.
//!
//! An IDA* node with no slack (moves left equal to its exact distance) can only
//! continue through such moves. One mask lookup then replaces applying, ranking and
//! looking up every child, of which only a few survive.

use std::thread;

use hypersolve_core::Move;

use crate::coord::Coordinate;
use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};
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
        let mut masks = vec![0u64; n];
        let threads = threads.max(1);
        let chunk = n.div_ceil(threads * 16).max(1 << 12);
        let chunks: Vec<_> = masks.chunks_mut(chunk).collect();
        let chunks = std::sync::Mutex::new(chunks.into_iter().enumerate());
        thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    loop {
                        let Some((ci, out)) = chunks.lock().unwrap().next() else {
                            break;
                        };
                        let base = ci * chunk;
                        for (k, mask) in out.iter_mut().enumerate() {
                            let i = (base + k) as u64;
                            let d = depth.get(i);
                            if d == 0 {
                                continue;
                            }
                            let c = coord.unrank(i);
                            for (j, &m) in moves.iter().enumerate() {
                                if depth.get(coord.rank(&c.apply(m))) + 1 == d {
                                    *mask |= 1 << j;
                                }
                            }
                        }
                    }
                });
            }
        });
        DescentTable {
            masks: Words::Owned(masks.into()),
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
        let mut params = [0u64; N_PARAMS];
        params[0] = self.len as u64;
        let header = Header {
            kind: Kind::DescentTable,
            name: name.to_owned(),
            fingerprint,
            params,
            payload_len: 0,
            payload_hash: 0,
        };
        let bytes: Vec<u8> = self.masks().iter().flat_map(|w| w.to_le_bytes()).collect();
        write(path, header, &[&bytes])
    }

    /// Opens a file written by [`DescentTable::save`], memory-mapped.
    pub fn load(
        path: &std::path::Path,
        name: &str,
        fingerprint: u64,
        verify: bool,
    ) -> Result<DescentTable, FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        let mismatch = |why: &str| Err(FileError::Mismatch(why.to_owned()));
        if h.kind != Kind::DescentTable {
            return mismatch("not a descent table");
        }
        if h.name != name {
            return mismatch(&format!("built for `{}`, not `{name}`", h.name));
        }
        if h.fingerprint != fingerprint {
            return mismatch("built from different move or coordinate definitions");
        }
        let len = h.params[0] as usize;
        if h.payload_len != len as u64 * 8 {
            return Err(FileError::CorruptHeader);
        }
        let masks = if cfg!(target_endian = "little") {
            Words::Mapped {
                map: m.map.clone(),
                offset: crate::file::HEADER_LEN,
                len,
            }
        } else {
            Words::Owned(
                m.payload()
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&c| u64::from_le_bytes(c))
                    .collect(),
            )
        };
        Ok(DescentTable { masks, len })
    }

    /// The descent mask of coordinate value `i`.
    #[inline(always)]
    pub fn get(&self, i: u64) -> u64 {
        self.masks()[i as usize]
    }

    /// Hints the CPU to load the mask of `i`.
    #[inline(always)]
    pub fn prefetch(&self, i: u64) {
        let w = &self.masks()[i as usize];
        #[cfg(target_arch = "x86_64")]
        // SAFETY: prefetching is a hint; any address is allowed, and this one is valid.
        unsafe {
            std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(
                std::ptr::from_ref(w).cast(),
            );
        }
        #[cfg(not(target_arch = "x86_64"))]
        let _ = w;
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
