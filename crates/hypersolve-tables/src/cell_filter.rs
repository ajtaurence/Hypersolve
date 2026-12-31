//! A filter that tells, for all the states that differ by a twist of one cell at once,
//! whether any of them may be within a radius of solved.
//!
//! It is a blocked Bloom filter of [`Cube::cell_hash`]: each key sets a few bits in one
//! cache line. It holds the keys of every state within the radius under all 92 moves, for
//! all four axes, and those of the inverses. So a miss is a proof, and a hit is not.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use hypersolve_core::{Cube, Move};

use crate::class_ball::{exact_layers, fingerprint, parallel_chunks};
use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};
use crate::table::{Words, prefetch as prefetch_line};

/// Words in a block (a cache line).
const BLOCK: usize = 8;

/// Where a key's block starts in a filter of `words` words.
#[inline(always)]
fn block_of(key: u64, words: usize) -> usize {
    (((key >> 32) * (words / BLOCK) as u64) >> 32) as usize * BLOCK
}

/// Hints the CPU to load what [`contains`] reads for this key.
#[inline(always)]
pub(crate) fn prefetch(words: &[u64], key: u64) {
    prefetch_line(&words[block_of(key, words.len())]);
}

/// Whether the filter in `words`, with `BITS` bits a key, may hold the key.
#[inline(always)]
pub(crate) fn contains<const BITS: usize>(words: &[u64], key: u64) -> bool {
    let block = &words[block_of(key, words.len())..][..BLOCK];
    (0..BITS).fold(true, |all, i| {
        let bit = key as usize >> (9 * i) & 511;
        all & (block[bit / 64] >> (bit % 64) & 1 == 1)
    })
}

/// A filter while it is filled, from many threads.
pub(crate) struct Filling<'a, const BITS: usize>(&'a [AtomicU64]);

impl<const BITS: usize> Filling<'_, BITS> {
    pub(crate) fn new(words: &mut [u64]) -> Filling<'_, BITS> {
        // SAFETY: the slice is borrowed mutably, so nothing else reads it meanwhile, and
        // AtomicU64 has u64's layout (and alignment, where it exists on 64-bit targets).
        Filling(unsafe {
            std::slice::from_raw_parts(
                words.as_mut_ptr().cast::<AtomicU64>().cast_const(),
                words.len(),
            )
        })
    }

    fn insert(&self, key: u64) {
        let block = block_of(key, self.0.len());
        for i in 0..BITS {
            let bit = key as usize >> (9 * i) & 511;
            let (word, mask) = (&self.0[block + bit / 64], 1 << (bit % 64));
            if word.load(Ordering::Relaxed) & mask == 0 {
                word.fetch_or(mask, Ordering::Relaxed);
            }
        }
    }

    /// Queues the keys of `c`, but for the axis `skip`, and of its inverse, inserting
    /// those queued before.
    pub(crate) fn queue(&self, c: &Cube, skip: Option<usize>, queue: &mut Vec<u64>) {
        const ALL: [usize; 4] = [0, 1, 2, 3];
        let keys = [c.cell_hashes(ALL), c.inverse().cell_hashes(ALL)];
        for (i, &key) in keys.as_flattened().iter().enumerate() {
            if Some(i) != skip {
                crate::table::prefetch(&self.0[block_of(key, self.0.len())]);
                queue.push(key);
            }
        }
        if queue.len() >= 64 {
            self.flush(queue);
        }
    }

    pub(crate) fn flush(&self, queue: &mut Vec<u64>) {
        for key in queue.drain(..) {
            self.insert(key);
        }
    }
}

/// Bits set for each key.
const BITS: usize = 4;

/// The largest radius offered.
pub const MAX_RADIUS: u8 = 6;

/// The filter; see the module docs.
pub struct CellFilter {
    words: Words,
    radius: u8,
}

impl std::fmt::Debug for CellFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CellFilter")
            .field("radius", &self.radius)
            .field("bytes", &self.bytes())
            .finish()
    }
}

impl CellFilter {
    /// Fills a filter of `bytes` (a multiple of 64) for `radius` (1 to [`MAX_RADIUS`]), on
    /// `threads` threads. A larger one has fewer false hits.
    pub fn build(radius: u8, bytes: usize, threads: usize) -> CellFilter {
        assert!(bytes > 0 && bytes.is_multiple_of(BLOCK * 8));
        assert!((1..=MAX_RADIUS).contains(&radius));
        let moves: Vec<Move> = Move::all().collect();
        let layers = exact_layers(radius.into(), &moves, threads);
        let mut words = vec![0u64; bytes / 8].into_boxed_slice();
        let filling = Filling::<BITS>::new(&mut words);
        for (d, layer) in layers.iter().enumerate() {
            let last = d + 1 == usize::from(radius);
            parallel_chunks(layer.len(), threads, |r| {
                let mut queue = Vec::with_capacity(128);
                for &x in &layer[r] {
                    let c = Cube::from_bytes(x.to_le_bytes()).expect("a state");
                    filling.queue(&c, None, &mut queue);
                    if last {
                        // Every child, even if its class was seen: telling that by a
                        // hash could lose one that shares it.
                        for c in [c, c.inverse()] {
                            for &m in &moves {
                                // Its key for the cell just twisted is `c`'s.
                                filling.queue(&c.apply(m), Some(m.axis()), &mut queue);
                            }
                        }
                    }
                }
                filling.flush(&mut queue);
            });
        }
        CellFilter {
            words: Words::Owned(words),
            radius,
        }
    }

    pub fn radius(&self) -> u8 {
        self.radius
    }

    /// Hints the CPU to load what [`CellFilter::contains`] reads for this key.
    #[inline(always)]
    pub fn prefetch(&self, key: u64) {
        prefetch(self.words.as_slice(), key);
    }

    /// Whether a twist of the cell on an axis (or none) may lead within the radius from
    /// a state, given its [`Cube::cell_hash`] for the axis.
    #[inline(always)]
    pub fn contains(&self, key: u64) -> bool {
        contains::<BITS>(self.words.as_slice(), key)
    }

    pub fn bytes(&self) -> usize {
        self.words.as_slice().len() * 8
    }

    /// Copies the filter into memory backed by transparent huge pages where available.
    pub fn make_resident(&mut self) {
        self.words = self.words.resident();
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut params = [0; N_PARAMS];
        params[0] = self.radius.into();
        params[1] = BITS as u64;
        let header = Header {
            kind: Kind::CellFilter,
            name: "cells".to_owned(),
            fingerprint: fingerprint(),
            params,
            payload_len: 0,
            payload_hash: 0,
        };
        self.words
            .with_le_bytes(|bytes| write(path, header, &[bytes]))
    }

    pub fn load(
        path: &Path,
        radius: u8,
        bytes: usize,
        verify: bool,
    ) -> Result<CellFilter, FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        if h.kind != Kind::CellFilter
            || h.fingerprint != fingerprint()
            || h.params[..2] != [radius.into(), BITS as u64]
        {
            return Err(FileError::Mismatch("not this cell filter".to_owned()));
        }
        if h.payload_len != bytes as u64 {
            return Err(FileError::Mismatch(
                "a cell filter of another size".to_owned(),
            ));
        }
        Ok(CellFilter {
            words: Words::from_payload(&m, bytes / 8),
            radius,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng};

    #[test]
    fn never_misses_a_state_within_the_radius() {
        const RADIUS: u8 = 3;
        let bytes = 1 << 16;
        let filter = CellFilter::build(RADIUS, bytes, 4);
        let path = std::env::temp_dir().join(format!("hstab-cells-{}.hstab", std::process::id()));
        filter.save(&path).unwrap();
        assert!(CellFilter::load(&path, RADIUS, bytes * 2, true).is_err());
        let filter = CellFilter::load(&path, RADIUS, bytes, true).unwrap();
        std::fs::remove_file(&path).unwrap();

        let moves: Vec<Move> = Move::all().collect();
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        let mut walk = |n: u8| {
            (0..n).fold(Cube::SOLVED, |c, _| {
                c.apply(moves[rng.random_range(0..moves.len())])
            })
        };
        for i in 0..20_000 {
            // Within the radius, then any twist: its cell leads back.
            let (c, m) = (walk(i as u8 % (RADIUS + 1)), moves[i % moves.len()]);
            assert!(filter.contains(c.apply(m).cell_hash(m.axis())));
            assert!(
                c.cell_hashes([0, 1, 2, 3])
                    .iter()
                    .all(|&k| filter.contains(k))
            );
        }
        let hits = (0..20_000).filter(|i| filter.contains(walk(30).cell_hash(i % 4)));
        let hits = hits.count();
        assert!(hits < 1_000, "{hits}");
    }
}
