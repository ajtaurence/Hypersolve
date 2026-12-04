//! Packed distance tables over a coordinate, built by parallel breadth-first search.
//!
//! Two encodings:
//! - [`Encoding::Mod3`]: 2 bits per entry, the distance mod 3. Exact distances are
//!   recovered incrementally (a child's distance is within ±1 of its parent's) or by
//!   descending to solved ([`DepthTable::exact_depth`]).
//! - [`Encoding::Nibble`]: 4 bits per entry, the exact distance (up to 14).
//!
//! Construction alternates two strategies per layer: *push* (expand the explicit
//! frontier, setting children with atomic AND) while the frontier is small, then
//! *pull* (each thread scans its own block of unvisited entries and checks whether any
//! neighbour is in the current layer), which needs no frontier list and no atomics on
//! writes. Pull relies on the move set being closed under inverses.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use hypersolve_core::kernels::{self, Kernel, WithKernel};
use hypersolve_core::{Cube, Move, N_MOVES};

use crate::coord::{Coordinate, is_symmetric};

/// How distances are packed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    /// 2 bits: distance mod 3; `3` = unreached.
    Mod3,
    /// 4 bits: exact distance up to 14; `15` = unreached.
    Nibble,
}

impl Encoding {
    pub const fn bits(self) -> u32 {
        match self {
            Encoding::Mod3 => 2,
            Encoding::Nibble => 4,
        }
    }

    /// Entries per 64-bit word.
    pub const fn per_word(self) -> u64 {
        64 / self.bits() as u64
    }

    /// The stored value meaning "not reached".
    pub const fn unreached(self) -> u8 {
        (1 << self.bits()) - 1
    }

    pub const fn encode(self, depth: u8) -> u8 {
        match self {
            Encoding::Mod3 => depth % 3,
            Encoding::Nibble => depth,
        }
    }

    pub(crate) fn id(self) -> u64 {
        match self {
            Encoding::Mod3 => 1,
            Encoding::Nibble => 2,
        }
    }

    pub(crate) fn from_id(id: u64) -> Option<Encoding> {
        match id {
            1 => Some(Encoding::Mod3),
            2 => Some(Encoding::Nibble),
            _ => None,
        }
    }
}

/// Backing storage: owned, or a memory-mapped file.
pub(crate) enum Words {
    Owned(Vec<u64>),
    Mapped {
        map: Arc<memmap2::Mmap>,
        offset: usize,
        len: usize,
    },
}

impl Words {
    fn as_slice(&self) -> &[u64] {
        match self {
            Words::Owned(v) => v,
            Words::Mapped { map, offset, len } => {
                let bytes = &map[*offset..*offset + len * 8];
                // SAFETY: the file module only creates mappings whose payload offset is
                // page aligned (so 8-byte aligned) and `len * 8` bytes long, and u64 has
                // no invalid bit patterns.
                unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<u64>(), *len) }
            }
        }
    }
}

/// A packed table of distances from solved over a coordinate.
pub struct DepthTable {
    encoding: Encoding,
    size: u64,
    words: Words,
    /// Number of entries at each distance.
    layers: Vec<u64>,
}

impl std::fmt::Debug for DepthTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DepthTable")
            .field("encoding", &self.encoding)
            .field("size", &self.size)
            .field("layers", &self.layers)
            .finish()
    }
}

impl DepthTable {
    pub(crate) fn from_parts(
        encoding: Encoding,
        size: u64,
        words: Words,
        layers: Vec<u64>,
    ) -> Self {
        assert_eq!(
            words.as_slice().len() as u64,
            size.div_ceil(encoding.per_word())
        );
        DepthTable {
            encoding,
            size,
            words,
            layers,
        }
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// Entries at each distance; its length minus one is the table's radius.
    pub fn layers(&self) -> &[u64] {
        &self.layers
    }

    /// The largest distance in the table.
    pub fn radius(&self) -> u8 {
        (self.layers.len() - 1) as u8
    }

    pub fn words(&self) -> &[u64] {
        self.words.as_slice()
    }

    /// Bytes of table data.
    pub fn bytes(&self) -> usize {
        self.words().len() * 8
    }

    /// The stored value at `i` (see [`Encoding`]).
    #[inline]
    pub fn get(&self, i: u64) -> u8 {
        let per = self.encoding.per_word();
        let bits = self.encoding.bits();
        let w = self.words()[(i / per) as usize];
        ((w >> ((i % per) as u32 * bits)) & u64::from(self.encoding.unreached())) as u8
    }

    /// The exact distance of entry `i`. For [`Encoding::Nibble`] this is a lookup; for
    /// [`Encoding::Mod3`] it descends to solved, costing up to `radius × |moves|`
    /// coordinate moves, so use it only at search roots.
    pub fn exact_depth<C: Coordinate + ?Sized>(
        &self,
        coord: &C,
        moves: &[Move],
        mut i: u64,
    ) -> Option<u8> {
        let v = self.get(i);
        if v == self.encoding.unreached() {
            return None;
        }
        if self.encoding == Encoding::Nibble {
            return Some(v);
        }
        let root = coord.rank(&Cube::SOLVED);
        let mut depth = 0;
        let mut v = v;
        while i != root {
            let want = (v + 2) % 3;
            let rep = coord.unrank(i);
            i = moves
                .iter()
                .map(|&m| coord.rank(&rep.apply(m)))
                .find(|&j| self.get(j) == want)
                .expect("every reached entry but solved has a neighbour one step closer");
            v = want;
            depth += 1;
        }
        Some(depth)
    }

    /// Decodes a [`Encoding::Mod3`] value of a neighbour of an entry at exact distance
    /// `parent`: the neighbour is at `parent - 1`, `parent` or `parent + 1`.
    #[inline]
    pub fn decode_neighbour(parent: u8, value: u8) -> u8 {
        match (i16::from(value) - i16::from(parent % 3)).rem_euclid(3) {
            0 => parent,
            1 => parent + 1,
            _ => parent - 1,
        }
    }
}

impl DepthTable {
    /// Writes the table to `path` for coordinate `name` with the given fingerprint
    /// (see [`crate::file::fingerprint`]).
    pub fn save(
        &self,
        path: &std::path::Path,
        name: &str,
        fingerprint: u64,
    ) -> std::io::Result<()> {
        use crate::file::{Header, Kind, N_PARAMS, write};
        assert!(
            self.layers.len() + 3 <= N_PARAMS,
            "too many layers to record"
        );
        let mut params = [0u64; N_PARAMS];
        params[0] = self.size;
        params[1] = self.encoding.id();
        params[2] = self.layers.len() as u64;
        params[3..3 + self.layers.len()].copy_from_slice(&self.layers);
        let header = Header {
            kind: Kind::DepthTable,
            name: name.to_owned(),
            fingerprint,
            params,
            payload_len: 0,
            payload_hash: 0,
        };
        // Stored little-endian; on little-endian hosts that is the in-memory layout.
        let bytes: Vec<u8>;
        let payload: &[u8] = if cfg!(target_endian = "little") {
            let words = self.words();
            // SAFETY: u64 slices are valid byte slices of 8× the length.
            unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), words.len() * 8) }
        } else {
            bytes = self.words().iter().flat_map(|w| w.to_le_bytes()).collect();
            &bytes
        };
        write(path, header, &[payload])
    }

    /// Opens a table file, checking it was built for `name` with `fingerprint`. The
    /// data is memory-mapped, not copied.
    pub fn load(
        path: &std::path::Path,
        name: &str,
        fingerprint: u64,
        verify: bool,
    ) -> Result<DepthTable, crate::file::FileError> {
        use crate::file::{FileError, Kind, open};
        let m = open(path, verify)?;
        let h = &m.header;
        let mismatch = |why: &str| Err(FileError::Mismatch(why.to_owned()));
        if h.kind != Kind::DepthTable {
            return mismatch("not a depth table");
        }
        if h.name != name {
            return mismatch(&format!("built for `{}`, not `{name}`", h.name));
        }
        if h.fingerprint != fingerprint {
            return mismatch("built from different move or coordinate definitions");
        }
        let encoding = Encoding::from_id(h.params[1]).ok_or(FileError::CorruptHeader)?;
        let size = h.params[0];
        let n_layers = h.params[2] as usize;
        if n_layers == 0 || n_layers + 3 > h.params.len() {
            return Err(FileError::CorruptHeader);
        }
        let layers = h.params[3..3 + n_layers].to_vec();
        let len = size.div_ceil(encoding.per_word()) as usize;
        if h.payload_len != len as u64 * 8 {
            return Err(FileError::CorruptHeader);
        }
        let words = if cfg!(target_endian = "little") {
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
        Ok(DepthTable::from_parts(encoding, size, words, layers))
    }
}

/// Options for [`build`].
#[derive(Clone, Copy)]
pub struct BuildOptions<'a> {
    /// Worker threads (at least 1).
    pub threads: usize,
    /// Called after each layer with (distance, entries at that distance).
    pub progress: Option<&'a (dyn Fn(u8, u64) + Sync)>,
}

impl std::fmt::Debug for BuildOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuildOptions")
            .field("threads", &self.threads)
            .finish()
    }
}

impl Default for BuildOptions<'_> {
    fn default() -> Self {
        BuildOptions {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            progress: None,
        }
    }
}

/// Builds the table of distances from solved over `coord` using `moves`, which must
/// be closed under inverses and make `coord` well defined.
pub fn build<C: Coordinate>(
    coord: &C,
    moves: &[Move],
    encoding: Encoding,
    options: BuildOptions<'_>,
) -> DepthTable {
    struct Job<'a, C> {
        coord: &'a C,
        moves: &'a [Move],
        encoding: Encoding,
        options: BuildOptions<'a>,
    }
    impl<C: Coordinate> WithKernel for Job<'_, C> {
        type Output = DepthTable;
        fn run<K: Kernel>(self, k: K) -> DepthTable {
            build_with(k, self.coord, self.moves, self.encoding, self.options)
        }
    }
    kernels::dispatch(Job {
        coord,
        moves,
        encoding,
        options,
    })
}

struct Cells<'a> {
    words: &'a [AtomicU64],
    encoding: Encoding,
}

impl Cells<'_> {
    #[inline]
    fn locate(&self, i: u64) -> (usize, u32) {
        let per = self.encoding.per_word();
        ((i / per) as usize, (i % per) as u32 * self.encoding.bits())
    }

    #[inline]
    fn get(&self, i: u64) -> u8 {
        let (w, shift) = self.locate(i);
        ((self.words[w].load(Ordering::Relaxed) >> shift) & u64::from(self.encoding.unreached()))
            as u8
    }

    /// Sets an unreached entry to `value`; returns whether this call reached it.
    #[inline]
    fn try_set(&self, i: u64, value: u8) -> bool {
        let (w, shift) = self.locate(i);
        let mask = u64::from(self.encoding.unreached());
        let word = &self.words[w];
        if (word.load(Ordering::Relaxed) >> shift) & mask != mask {
            return false;
        }
        let clear = (mask ^ u64::from(value)) << shift;
        let prev = word.fetch_and(!clear, Ordering::Relaxed);
        (prev >> shift) & mask == mask
    }
}

fn build_with<C: Coordinate, K: Kernel>(
    k: K,
    coord: &C,
    moves: &[Move],
    encoding: Encoding,
    options: BuildOptions<'_>,
) -> DepthTable {
    assert!(
        is_symmetric(moves),
        "move set must be closed under inverses"
    );
    let size = coord.size();
    let per = encoding.per_word();
    let n_words = size.div_ceil(per) as usize;
    let words: Vec<AtomicU64> = (0..n_words).map(|_| AtomicU64::new(u64::MAX)).collect();
    let cells = Cells {
        words: &words,
        encoding,
    };
    let threads = options.threads.max(1);
    let mut allowed = [false; N_MOVES];
    for m in moves {
        allowed[m.index()] = true;
    }

    let root = coord.rank(&Cube::SOLVED);
    cells.try_set(root, encoding.encode(0));
    let mut layers = vec![1u64];
    let mut reached = 1u64;
    // The current layer as a list, while it is small; otherwise push scans the table.
    let mut frontier: Option<Vec<u64>> = Some(vec![root]);
    if let Some(p) = options.progress {
        p(0, 1);
    }

    while reached < size {
        let depth = (layers.len() - 1) as u8;
        assert!(
            encoding == Encoding::Mod3 || depth + 1 < encoding.unreached(),
            "distance exceeds what the encoding can store"
        );
        let current = encoding.encode(depth);
        let next = encoding.encode(depth + 1);
        let layer = layers[depth as usize];
        let unreached = size - reached;

        // Push expands every entry of the layer; pull checks neighbours of every
        // unreached entry until one is in the layer (about size/layer tries each).
        let m = moves.len() as f64;
        let push_cost = layer as f64 * m;
        let pull_cost = unreached as f64 * m.min(size as f64 / layer as f64);
        let count = if push_cost <= pull_cost {
            let source = match &frontier {
                Some(list) => Source::List(list),
                None => Source::Scan { current, size },
            };
            let (count, found) = push_layer(k, coord, &allowed, &cells, source, next, threads);
            frontier = found;
            count
        } else {
            frontier = None;
            pull_layer(k, coord, &allowed, &cells, size, current, next, threads)
        };
        if count == 0 {
            break;
        }
        reached += count;
        layers.push(count);
        if let Some(p) = options.progress {
            p(depth + 1, count);
        }
    }

    let words: Vec<u64> = words.into_iter().map(AtomicU64::into_inner).collect();
    DepthTable::from_parts(encoding, size, Words::Owned(words), layers)
}

/// Where push finds the current layer.
#[derive(Copy, Clone)]
enum Source<'a> {
    List(&'a [u64]),
    /// Every entry whose value is `current`. With [`Encoding::Mod3`] this includes
    /// entries three layers back, whose neighbours are all reached; expanding them is
    /// wasted but harmless.
    Scan {
        current: u8,
        size: u64,
    },
}

/// Largest layer kept as an explicit list (entries).
const FRONTIER_LIST_CAP: usize = 1 << 24;

fn push_layer<C: Coordinate, K: Kernel>(
    k: K,
    coord: &C,
    allowed: &[bool; N_MOVES],
    cells: &Cells<'_>,
    source: Source<'_>,
    next: u8,
    threads: usize,
) -> (u64, Option<Vec<u64>>) {
    let per = cells.encoding.per_word();
    let (n_items, chunk) = match source {
        Source::List(list) => (list.len(), 1024),
        Source::Scan { .. } => (cells.words.len(), 256),
    };
    let cursor = AtomicUsize::new(0);
    let collected = AtomicUsize::new(0);
    let results: Vec<(u64, Vec<u64>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut count = 0u64;
                    let mut found = Vec::new();
                    let mut collecting = true;
                    let mut children = [Cube::SOLVED; N_MOVES];
                    let mut expand = |x: u64| {
                        k.expand(&coord.unrank(x), &mut children);
                        for (child, _) in children.iter().zip(allowed).filter(|(_, a)| **a) {
                            let y = coord.rank(child);
                            if cells.try_set(y, next) {
                                count += 1;
                                if collecting {
                                    found.push(y);
                                    if collected.fetch_add(1, Ordering::Relaxed)
                                        >= FRONTIER_LIST_CAP
                                    {
                                        collecting = false;
                                    }
                                }
                            }
                        }
                    };
                    loop {
                        let start = cursor.fetch_add(chunk, Ordering::Relaxed);
                        if start >= n_items {
                            break;
                        }
                        let end = (start + chunk).min(n_items);
                        match source {
                            Source::List(list) => list[start..end].iter().for_each(|&x| expand(x)),
                            Source::Scan { current, size } => {
                                for i in start as u64 * per..(end as u64 * per).min(size) {
                                    if cells.get(i) == current {
                                        expand(i);
                                    }
                                }
                            }
                        }
                    }
                    (count, found)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let count = results.iter().map(|r| r.0).sum();
    let frontier = (collected.load(Ordering::Relaxed) <= FRONTIER_LIST_CAP)
        .then(|| results.into_iter().flat_map(|r| r.1).collect());
    (count, frontier)
}

#[allow(clippy::too_many_arguments)]
fn pull_layer<C: Coordinate, K: Kernel>(
    k: K,
    coord: &C,
    allowed: &[bool; N_MOVES],
    cells: &Cells<'_>,
    size: u64,
    current: u8,
    next: u8,
    threads: usize,
) -> u64 {
    const CHUNK: usize = 256;
    let encoding = cells.encoding;
    let per = encoding.per_word();
    let bits = encoding.bits();
    let mask = u64::from(encoding.unreached());
    let cursor = AtomicUsize::new(0);
    let n_words = cells.words.len();
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut count = 0u64;
                    let mut children = [Cube::SOLVED; N_MOVES];
                    loop {
                        let start = cursor.fetch_add(CHUNK, Ordering::Relaxed);
                        if start >= n_words {
                            break;
                        }
                        for w in start..(start + CHUNK).min(n_words) {
                            let old = cells.words[w].load(Ordering::Relaxed);
                            let mut new = old;
                            for slot in 0..per {
                                let i = w as u64 * per + slot;
                                if i >= size {
                                    break;
                                }
                                let shift = slot as u32 * bits;
                                if (old >> shift) & mask != mask {
                                    continue;
                                }
                                k.expand(&coord.unrank(i), &mut children);
                                let hit = children.iter().zip(allowed).any(|(child, a)| {
                                    *a && cells.get(coord.rank(child)) == current
                                });
                                if hit {
                                    new &= !((mask ^ u64::from(next)) << shift);
                                    count += 1;
                                }
                            }
                            if new != old {
                                // This thread owns word `w`; others only read it, and
                                // never mistake `next` for `current`.
                                cells.words[w].store(new, Ordering::Relaxed);
                            }
                        }
                    }
                    count
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coord::{C3Orientation, IoSeparation, K4Orientation, stabilizing_moves};

    fn all_moves() -> Vec<Move> {
        Move::all().collect()
    }

    /// Distance histogram of C3 orientation under H1's 44 moves, from the research
    /// project.
    #[test]
    fn c3_under_h1_matches_research() {
        let h1 = stabilizing_moves(&K4Orientation);
        for encoding in [Encoding::Mod3, Encoding::Nibble] {
            let t = build(&C3Orientation, &h1, encoding, BuildOptions::default());
            assert_eq!(
                t.layers(),
                [1, 4, 34, 552, 10_242, 157_528, 1_739_808, 2_857_168, 17_632]
            );
        }
    }

    #[test]
    fn mod3_and_nibble_agree() {
        let moves = all_moves();
        let a = build(
            &IoSeparation,
            &moves,
            Encoding::Mod3,
            BuildOptions::default(),
        );
        let b = build(
            &IoSeparation,
            &moves,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        assert_eq!(a.layers(), b.layers());
        for i in 0..IoSeparation.size() {
            let d = b.get(i);
            assert_eq!(a.get(i), d % 3);
            assert_eq!(a.exact_depth(&IoSeparation, &moves, i), Some(d));
        }
    }

    #[test]
    fn single_thread_matches_parallel() {
        let moves = all_moves();
        let one = build(
            &IoSeparation,
            &moves,
            Encoding::Nibble,
            BuildOptions {
                threads: 1,
                progress: None,
            },
        );
        let many = build(
            &IoSeparation,
            &moves,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        assert_eq!(one.words(), many.words());
    }

    #[test]
    fn decode_neighbour() {
        for parent in 1..20u8 {
            for d in [parent - 1, parent, parent + 1] {
                assert_eq!(DepthTable::decode_neighbour(parent, d % 3), d);
            }
        }
    }

    /// Distances are lower bounds: a coordinate's distance never exceeds the number of
    /// moves used to scramble.
    #[test]
    fn distances_bound_scrambles() {
        let moves = all_moves();
        let t = build(
            &IoSeparation,
            &moves,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        let mut c = Cube::SOLVED;
        for (n, m) in Move::all().cycle().step_by(7).take(40).enumerate() {
            c = c.apply(m);
            assert!(t.get(IoSeparation.rank(&c)) as usize <= n + 1);
        }
    }
}
