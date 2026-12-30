//! The states of [`H1`](crate::subgroup) near solved under its own 44 moves, for the
//! fast solver's two-phase search: once a path has reached H1, one lookup tells whether
//! at most `b` more moves can solve it.
//!
//! There is a set for each distance below [`RADIUS`], holding the classes (under the 384
//! frames and inversion) within it. A set stores 16-bit tags of [`Cube::class_hash`] in
//! cache lines of 32, with linear probing between lines.
//!
//! For [`RADIUS`] itself there is a filter instead, which answers for all the states that
//! differ by a twist of one cell at once: whether any of them is within. It holds the
//! [`Cube::cell_hash`] of every state within, for all four axes. So one state is ruled out
//! by a miss on any axis.
//!
//! A state within a distance is always found, except that about one in 10⁵ is missing
//! for the larger distances: the search that fills the tables goes on from only one state
//! of each class, or of two with equal tags. A state outside is reported as inside about
//! once in 2000 lookups of a set, or in 6 probes of the filter. So a hit must be verified,
//! and a miss is not a proof.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};

use hypersolve_core::Cube;
use xxhash_rust::xxh3::xxh3_64;

use crate::cell_filter;
use crate::class_ball::parallel_chunks;
use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};
use crate::subgroup::h1_moves;
use crate::table::{Words, prefetch, prefetch_word};

/// The largest distance covered.
pub const RADIUS: usize = 8;

/// Tags per bucket (64 bytes).
const BUCKET: usize = 32;

/// Classes within each distance, about.
const WITHIN: [usize; RADIUS + 1] = [
    1,
    5,
    35,
    375,
    4_644,
    72_361,
    1_269_020,
    23_866_952,
    463_100_000,
];

/// Buckets for `n` classes, at most 85% full.
fn buckets_for(n: usize) -> usize {
    (n * 20).div_ceil(17 * BUCKET) + 2
}

/// Where each set's buckets start, and where the last one's end.
fn layout() -> [usize; RADIUS + 1] {
    let mut starts = [0; RADIUS + 1];
    for (d, &n) in WITHIN[..RADIUS].iter().enumerate() {
        starts[d + 1] = starts[d] + buckets_for(n);
    }
    starts
}

fn total_words() -> usize {
    layout()[RADIUS] * BUCKET / 4 + CELL_WORDS
}

/// The sets; see the module docs.
pub struct H1Ball {
    /// Four tags per word, the first in the low bits.
    words: Words,
    starts: [usize; RADIUS + 1],
    /// Where the filter starts in `words`; it takes the rest.
    cells: usize,
}

impl std::fmt::Debug for H1Ball {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H1Ball")
            .field("starts", &self.starts)
            .finish()
    }
}

#[inline(always)]
fn tag_of(key: u64) -> u16 {
    (key as u16).max(1)
}

/// The bucket for `key` among `n`: from its high half, independent of the tag.
#[inline(always)]
fn bucket_of(key: u64, n: usize) -> usize {
    (((key >> 32) * n as u64) >> 32) as usize
}

/// Words of the filter of cell hashes.
const CELL_WORDS: usize = 1 << 27;

/// Bits the filter sets for a key.
const CELL_BITS: usize = 2;

/// A set while it is filled, from many threads.
struct Filling<'a> {
    slots: &'a [AtomicU16],
}

impl Filling<'_> {
    fn new(words: &mut [u64]) -> Filling<'_> {
        // SAFETY: the slice is borrowed mutably, so nothing else reads it meanwhile; a
        // u64 is four u16s, less strictly aligned, and AtomicU16 has u16's layout.
        let slots = unsafe {
            std::slice::from_raw_parts(
                words.as_mut_ptr().cast::<AtomicU16>().cast_const(),
                words.len() * 4,
            )
        };
        Filling { slots }
    }

    fn prefetch(&self, key: u64) {
        prefetch(&self.slots[bucket_of(key, self.slots.len() / BUCKET) * BUCKET]);
    }

    /// Inserts a class unless its tag is already in the chain; returns whether it did.
    fn insert(&self, key: u64) -> bool {
        let tag = tag_of(key);
        let mut i = bucket_of(key, self.slots.len() / BUCKET) * BUCKET;
        loop {
            // The low lanes first, whatever the byte order.
            let slot = &self.slots[if cfg!(target_endian = "little") {
                i
            } else {
                i ^ 3
            }];
            let mut v = slot.load(Ordering::Relaxed);
            if v == 0 {
                match slot.compare_exchange(0, tag, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => return true,
                    Err(now) => v = now,
                }
            }
            if v == tag {
                return false;
            }
            i += 1;
            if i == self.slots.len() {
                i = 0;
            }
        }
    }
}

/// Ties a file to the moves and to the hash.
fn fingerprint() -> u64 {
    let moves = h1_moves();
    let mut data = Vec::new();
    let mut c = Cube::SOLVED;
    for i in 0..256 {
        c = c.apply(moves[(i * i + i / 7) % moves.len()]);
        data.extend_from_slice(&c.bytes());
        data.extend_from_slice(&c.class_hash().to_le_bytes());
        data.extend_from_slice(&c.cell_hash(i % 4).to_le_bytes());
    }
    xxh3_64(&data)
}

impl H1Ball {
    /// Breadth-first search from solved with the 44 moves of H1, on `threads` threads.
    pub fn build(threads: usize) -> H1Ball {
        let moves = h1_moves();
        let starts = layout();
        let mut words = vec![0u64; total_words()].into_boxed_slice();
        // Only to tell which states of the outermost layer are new.
        let mut outer = vec![0u64; buckets_for(WITHIN[RADIUS]) * BUCKET / 4].into_boxed_slice();
        let mut rest = &mut words[..];
        let mut sets: Vec<Filling<'_>> = (0..RADIUS)
            .map(|d| {
                let len = (starts[d + 1] - starts[d]) * BUCKET / 4;
                let (set, after) = std::mem::take(&mut rest).split_at_mut(len);
                rest = after;
                Filling::new(set)
            })
            .collect();
        sets.push(Filling::new(&mut outer));
        let cells = cell_filter::Filling::<CELL_BITS>::new(rest);
        let mut queue = Vec::new();
        cells.queue(&Cube::SOLVED, None, &mut queue);
        cells.flush(&mut queue);

        // The states at the current distance, and the keys of all so far. Up to RAW, every
        // state of H1 is kept: two of the same class can have neighbors in H1 that are not,
        // if the frame between them doesn't keep H1. That needs a symmetric state, and
        // those are rare farther out, where one state stands for its class.
        let mut layer = vec![Cube::SOLVED];
        let mut within = vec![Cube::SOLVED.class_hash()];
        sets[0].insert(within[0]);
        const RAW: usize = 4;
        let mut seen = std::collections::HashSet::from([Cube::SOLVED]);
        for (d, set) in sets.iter().enumerate().skip(1) {
            let last = d == RADIUS;
            parallel_chunks(within.len(), threads, |r| {
                for &k in &within[r] {
                    set.insert(k);
                }
            });
            let found = Mutex::new(Vec::new());
            let filled = AtomicUsize::new(within.len());
            parallel_chunks(layer.len(), threads, |r| {
                let mut out = Vec::new();
                let mut children = Vec::with_capacity(moves.len());
                let mut queue = Vec::with_capacity(128);
                for c in &layer[r] {
                    let mut new = 0;
                    for c in [*c, c.inverse()] {
                        children.clear();
                        children.extend(moves.iter().map(|&m| {
                            let y = c.apply(m);
                            let key = y.class_hash();
                            set.prefetch(key);
                            (y, key, m.axis())
                        }));
                        for &(y, key, axis) in &children {
                            let inserted = set.insert(key);
                            new += usize::from(inserted);
                            if inserted || d <= RAW {
                                // Without the last twist it is one nearer, and in already.
                                cells.queue(&y, Some(axis), &mut queue);
                            }
                            if d <= RAW || inserted && !last {
                                out.push(y);
                            }
                        }
                    }
                    let n = filled.fetch_add(new, Ordering::Relaxed) + new;
                    assert!(
                        n * 20 < set.slots.len() * 19,
                        "H1 ball full at distance {d}: the size estimate was too small"
                    );
                }
                cells.flush(&mut queue);
                found.lock().unwrap().append(&mut out);
            });
            layer = found.into_inner().unwrap();
            if d <= RAW {
                layer.retain(|c| seen.insert(*c));
            }
            if !last {
                within.extend(layer.iter().map(|c| c.class_hash()));
                if d <= RAW {
                    within.sort_unstable();
                    within.dedup();
                }
            }
        }
        drop(sets);
        H1Ball {
            words: Words::Owned(words),
            starts,
            cells: total_words() - CELL_WORDS,
        }
    }

    /// Hints the CPU to load what [`H1Ball::within`] reads for this key.
    #[inline(always)]
    pub fn prefetch(&self, distance: usize, key: u64) {
        let start = self.starts[distance];
        let b = start + bucket_of(key, self.starts[distance + 1] - start);
        prefetch_word(&self.words.as_slice()[b * BUCKET / 4]);
    }

    /// Whether the state in H1 with this [`Cube::class_hash`] is within `distance` (less
    /// than [`RADIUS`]) of solved; see the module docs for the errors.
    #[inline(always)]
    pub fn within(&self, distance: usize, key: u64) -> bool {
        let (start, end) = (self.starts[distance], self.starts[distance + 1]);
        let words = self.words.as_slice();
        let tag = tag_of(key);
        let mut b = start + bucket_of(key, end - start);
        loop {
            let line: &[u64; BUCKET / 4] = words[b * BUCKET / 4..][..BUCKET / 4]
                .try_into()
                .expect("a bucket");
            // SAFETY: the same bytes, less strictly aligned.
            let lanes: &[u16; BUCKET] = unsafe { &*line.as_ptr().cast() };
            if lanes.iter().fold(false, |found, &t| found | (t == tag)) {
                return true;
            }
            if line[BUCKET / 4 - 1] >> 48 == 0 {
                return false;
            }
            b += 1;
            if b == end {
                b = start;
            }
        }
    }

    /// Hints the CPU to load what [`H1Ball::cell_within`] reads for this key.
    #[inline(always)]
    pub fn prefetch_cell(&self, key: u64) {
        cell_filter::prefetch(&self.words.as_slice()[self.cells..], key);
    }

    /// Whether any of the states in H1 that differ from one by a twist of the cell on an
    /// axis may be within [`RADIUS`], given its [`Cube::cell_hash`] for the axis.
    #[inline(always)]
    pub fn cell_within(&self, key: u64) -> bool {
        cell_filter::contains::<CELL_BITS>(&self.words.as_slice()[self.cells..], key)
    }

    /// Bytes of the sets and the filter.
    pub fn table_bytes() -> usize {
        total_words() * 8
    }

    /// Copies the sets into memory backed by transparent huge pages where available.
    pub fn make_resident(&mut self) {
        self.words = self.words.resident();
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut params = [0; N_PARAMS];
        params[0] = RADIUS as u64;
        params[1] = self.starts[RADIUS] as u64;
        params[2] = CELL_WORDS as u64;
        params[3] = CELL_BITS as u64;
        let header = Header {
            kind: Kind::H1Ball,
            name: "h1-ball".to_owned(),
            fingerprint: fingerprint(),
            params,
            payload_len: 0,
            payload_hash: 0,
        };
        self.words
            .with_le_bytes(|bytes| write(path, header, &[bytes]))
    }

    pub fn load(path: &Path, verify: bool) -> Result<H1Ball, FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        let starts = layout();
        if h.kind != Kind::H1Ball
            || h.fingerprint != fingerprint()
            || h.params[..4] != [RADIUS, starts[RADIUS], CELL_WORDS, CELL_BITS].map(|x| x as u64)
        {
            return Err(FileError::Mismatch("not this ball of H1".to_owned()));
        }
        let len = total_words();
        if h.payload_len != len as u64 * 8 {
            return Err(FileError::CorruptHeader);
        }
        Ok(H1Ball {
            words: Words::from_payload(&m, len),
            starts,
            cells: len - CELL_WORDS,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::sequence::SequenceFilter;

    #[test]
    #[ignore = "slow without optimizations"]
    fn holds_every_short_walk() {
        let ball = H1Ball::build(crate::table::BuildOptions::default().threads);
        let dir = std::env::temp_dir().join(format!("hstab-h1-ball-{}", std::process::id()));
        let path = dir.join("b.hstab");
        ball.save(&path).unwrap();
        let ball = H1Ball::load(&path, true).unwrap();
        std::fs::remove_dir_all(dir).unwrap();

        let moves = h1_moves();
        let filter = SequenceFilter::new(&moves);
        let mut x = 1u64;
        let mut random = |n: usize| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) as usize % n
        };
        let mut walk = |n: usize| {
            let (mut c, mut f) = (Cube::SOLVED, filter.start());
            for _ in 0..n {
                let m = loop {
                    let m = random(moves.len());
                    if filter.mask(f) >> m & 1 == 1 {
                        break m;
                    }
                };
                c = c.apply(moves[m]);
                f = filter.next(f, m);
            }
            (c.class_hash(), c)
        };
        for d in 0..RADIUS {
            let missing = (0..100_000).filter(|_| !ball.within(d, walk(d).0)).count();
            assert!(missing <= if d <= 4 { 0 } else { 10 }, "{d}: {missing}");
        }
        let wrong = (0..100_000)
            .filter(|_| ball.within(RADIUS - 1, walk(40).0))
            .count();
        assert!(wrong < 100, "{wrong}");

        // A walk of 8, then any twist: the filter must say yes.
        let missing = (0..100_000)
            .filter(|i| {
                !ball.cell_within(
                    walk(RADIUS)
                        .1
                        .apply(moves[i % 44])
                        .cell_hash(moves[i % 44].axis()),
                )
            })
            .count();
        assert!(missing <= 20, "{missing}");
        let wrong = (0..100_000)
            .filter(|i| ball.cell_within(walk(40).1.cell_hash(i % 4)))
            .count();
        println!("{:.1}% false hits in the filter", wrong as f64 / 1e3);
        assert!(wrong < 40_000, "{wrong}");
    }
}
