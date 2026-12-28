//! Packed distance tables over a coordinate, built by parallel breadth-first search.
//!
//! Two encodings:
//! - [`Encoding::Mod3`]: 2 bits per entry, the distance mod 3. Exact distances are
//!   recovered incrementally (a child's distance is within ±1 of its parent's) or by
//!   descending to solved ([`DepthTable::exact_depth`]).
//! - [`Encoding::Nibble`]: 4 bits per entry, the exact distance (up to 14).
//! - [`Encoding::Window`]: 2 bits per entry, the distance clamped to a window of
//!   four values. Lookups need no context (unlike Mod3), which suits states that are
//!   not neighbors of anything already looked up, such as other symmetry views.
//!
//! Construction alternates two strategies per layer: *push* (expand the explicit
//! frontier, setting children with atomic AND) while the frontier is small, then
//! *pull* (each thread scans its own block of unvisited entries and checks whether any
//! neighbor is in the current layer), which needs no frontier list and no atomics on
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
    /// 4 bits: exact distance up to 14; `15` = more than 14 (or unreachable). Builds
    /// stop after depth 14, so deeper coordinates give *capped* tables whose entries
    /// are still admissible lower bounds.
    Nibble,
    /// 2 bits: `clamp(distance, base, base + 3) - base`. A value `v > 0` means the
    /// distance is exactly `base + v` (at least `base + 3` for `v = 3`); `0` means at
    /// most `base`. Built from a Nibble build, and every entry must be reached.
    Window { base: u8 },
}

impl Encoding {
    pub const fn bits(self) -> u32 {
        match self {
            Encoding::Mod3 | Encoding::Window { .. } => 2,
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
            Encoding::Window { base } => {
                let v = depth.saturating_sub(base);
                if v > 3 { 3 } else { v }
            }
        }
    }

    pub(crate) fn id(self) -> u64 {
        match self {
            Encoding::Mod3 => 1,
            Encoding::Nibble => 2,
            Encoding::Window { base } => 3 | u64::from(base) << 8,
        }
    }

    pub(crate) fn from_id(id: u64) -> Option<Encoding> {
        match id {
            1 => Some(Encoding::Mod3),
            2 => Some(Encoding::Nibble),
            id if id & 0xff == 3 && id >> 8 <= 14 => Some(Encoding::Window {
                base: (id >> 8) as u8,
            }),
            _ => None,
        }
    }
}

/// Backing storage: owned, or a memory-mapped file.
pub(crate) enum Words {
    Owned(Box<[u64]>),
    Mapped {
        map: Arc<memmap2::Mmap>,
        offset: usize,
        len: usize,
    },
}

impl Words {
    /// A copy in anonymous memory, advised to use transparent huge pages: random
    /// probes into a large table then miss the TLB far less than with 4 KiB pages of
    /// a mapped file. Falls back to a plain vector.
    pub(crate) fn resident(&self) -> Words {
        let words = self.as_slice();
        let bytes = words.len() * 8;
        let anon = || -> std::io::Result<memmap2::Mmap> {
            let mut map = memmap2::MmapMut::map_anon(bytes.max(1))?;
            #[cfg(target_os = "linux")]
            let _ = map.advise(memmap2::Advice::HugePage);
            for (dst, w) in map.as_chunks_mut::<8>().0.iter_mut().zip(words) {
                *dst = w.to_ne_bytes();
            }
            map.make_read_only()
        };
        match anon() {
            Ok(map) => Words::Mapped {
                map: Arc::new(map),
                offset: 0,
                len: words.len(),
            },
            Err(_) => Words::Owned(words.into()),
        }
    }

    /// The `len` words of a file's payload, mapped if the byte order allows.
    pub(crate) fn from_payload(m: &crate::file::Mapped, len: usize) -> Words {
        if cfg!(target_endian = "little") {
            Words::Mapped {
                map: m.map.clone(),
                offset: crate::file::HEADER_LEN,
                len,
            }
        } else {
            let words = m.payload().as_chunks::<8>().0;
            Words::Owned(words.iter().map(|&c| u64::from_le_bytes(c)).collect())
        }
    }

    /// Calls `f` with the words' little-endian bytes, as files store them.
    pub(crate) fn with_le_bytes<T>(&self, f: impl FnOnce(&[u8]) -> T) -> T {
        let words = self.as_slice();
        if cfg!(target_endian = "little") {
            // SAFETY: u64 slices are valid byte slices of 8× the length.
            f(unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), words.len() * 8) })
        } else {
            f(&words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>())
        }
    }

    pub(crate) fn as_slice(&self) -> &[u64] {
        match self {
            Words::Owned(v) => v,
            Words::Mapped { map, offset, len } => {
                let bytes = &map[*offset..*offset + len * 8];
                // SAFETY: mappings are page aligned, and the file module's payload offset
                // is too (so 8-byte aligned) and `len * 8` bytes long, and u64 has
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
    layers: Box<[u64]>,
    /// Entries beyond the last layer (a capped [`Encoding::Nibble`] table).
    beyond: u64,
}

impl std::fmt::Debug for DepthTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DepthTable")
            .field("encoding", &self.encoding)
            .field("size", &self.size)
            .field("layers", &self.layers)
            .field("beyond", &self.beyond)
            .finish()
    }
}

impl DepthTable {
    pub(crate) fn from_parts(
        encoding: Encoding,
        size: u64,
        words: Words,
        layers: Vec<u64>,
        beyond: u64,
    ) -> Self {
        assert_eq!(
            words.as_slice().len() as u64,
            size.div_ceil(encoding.per_word())
        );
        DepthTable {
            encoding,
            size,
            words,
            layers: layers.into(),
            beyond,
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

    /// Entries farther than [`DepthTable::radius`] (nonzero only for capped tables,
    /// or coordinates not connected to solved).
    pub fn beyond(&self) -> u64 {
        self.beyond
    }

    /// Whether some entries are only known to be farther than the radius.
    pub fn is_capped(&self) -> bool {
        self.beyond > 0
    }

    /// The largest distance stored exactly.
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

    /// Copies the entries into memory backed by huge pages where available (see
    /// [`DescentTable::make_resident`](crate::descent::DescentTable::make_resident)).
    pub fn make_resident(&mut self) {
        self.words = self.words.resident();
    }

    /// Hints that entry `i` will be read soon.
    #[inline]
    pub fn prefetch(&self, i: u64) {
        let w = &self.words()[(i / self.encoding.per_word()) as usize];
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

    /// The stored value at `i` (see [`Encoding`]). Hot loops should take a typed
    /// view once ([`DepthTable::nibble`], [`DepthTable::mod3`]) instead: this
    /// branches on the encoding and re-derives the storage on every call.
    #[inline]
    pub fn get(&self, i: u64) -> u8 {
        match self.encoding {
            Encoding::Mod3 => Mod3View {
                words: self.words(),
            }
            .get(i),
            Encoding::Nibble => NibbleView {
                words: self.words(),
            }
            .get(i),
            Encoding::Window { .. } => Mod3View {
                words: self.words(),
            }
            .get(i),
        }
    }

    /// A typed view of a [`Encoding::Nibble`] table.
    pub fn nibble(&self) -> Option<NibbleView<'_>> {
        (self.encoding == Encoding::Nibble).then(|| NibbleView {
            words: self.words(),
        })
    }

    /// A typed view of a [`Encoding::Mod3`] table.
    pub fn mod3(&self) -> Option<Mod3View<'_>> {
        (self.encoding == Encoding::Mod3).then(|| Mod3View {
            words: self.words(),
        })
    }

    /// A typed view of a [`Encoding::Window`] table.
    pub fn window(&self) -> Option<WindowView<'_>> {
        match self.encoding {
            Encoding::Window { base } => Some(WindowView {
                words: self.words(),
                base,
            }),
            _ => None,
        }
    }

    /// The same distances in [`Encoding::Window`] form. `self` must be an
    /// [`Encoding::Nibble`] table.
    pub fn to_window(&self, base: u8) -> DepthTable {
        let src = self.nibble().expect("to_window needs a Nibble table");
        let encoding = Encoding::Window { base };
        let n = self.size.div_ceil(32) as usize;
        let mut words = vec![0u64; n];
        let threads = std::thread::available_parallelism().map_or(1, |t| t.get());
        let chunk = n.div_ceil(threads).max(1);
        std::thread::scope(|s| {
            for (c, out) in words.chunks_mut(chunk).enumerate() {
                s.spawn(move || {
                    for (j, w) in out.iter_mut().enumerate() {
                        let first = ((c * chunk + j) as u64) * 32;
                        let mut v = 0u64;
                        for k in 0..32u64.min(self.size.saturating_sub(first)) {
                            v |= u64::from(encoding.encode(src.get(first + k))) << (2 * k);
                        }
                        *w = v;
                    }
                });
            }
        });
        DepthTable::from_parts(
            encoding,
            self.size,
            Words::Owned(words.into()),
            self.layers.to_vec(),
            self.beyond,
        )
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
        assert!(
            !matches!(self.encoding, Encoding::Window { .. }),
            "exact_depth needs a Mod3 or Nibble table"
        );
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
                .expect("every reached entry but solved has a neighbor one step closer");
            v = want;
            depth += 1;
        }
        Some(depth)
    }

    /// Decodes a [`Encoding::Mod3`] value of a neighbor of an entry at exact distance
    /// `parent`: the neighbor is at `parent - 1`, `parent` or `parent + 1`.
    ///
    /// Branch- and division-free: a 16-entry table indexed by `parent mod 3` and
    /// `value` (the `rem_euclid` form compiled to divisions and was 40% of the optimal
    /// solver's time).
    #[inline(always)]
    pub fn decode_neighbor(parent: u8, value: u8) -> u8 {
        // Entry (p, v): the change in distance, as a wrapping u8, when the parent's
        // distance is p mod 3 and the neighbor's stored value is v.
        const DELTA: [u8; 16] = {
            let mut t = [0u8; 16];
            let mut p = 0;
            while p < 3 {
                let mut v = 0;
                while v < 3 {
                    t[p * 4 + v] = match (v + 3 - p) % 3 {
                        0 => 0,
                        1 => 1,
                        _ => u8::MAX,
                    };
                    v += 1;
                }
                p += 1;
            }
            t
        };
        // `parent % 3` by a constant is a multiply, not a division.
        parent.wrapping_add(DELTA[(usize::from(parent % 3) << 2 | usize::from(value)) & 15])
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
        params[3] = self.beyond;
        params[4..4 + self.layers.len()].copy_from_slice(&self.layers);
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
        if n_layers == 0 || n_layers + 4 > h.params.len() {
            return Err(FileError::CorruptHeader);
        }
        let beyond = h.params[3];
        let layers = h.params[4..4 + n_layers].to_vec();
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
        Ok(DepthTable::from_parts(
            encoding, size, words, layers, beyond,
        ))
    }
}

/// A [`Encoding::Nibble`] table's entries: a plain slice and constant shifts, for
/// hot loops (measured 4.7 → 3.3 ns per random probe against [`DepthTable::get`]).
#[derive(Copy, Clone, Debug)]
pub struct NibbleView<'a> {
    words: &'a [u64],
}

impl NibbleView<'_> {
    #[inline]
    pub fn get(self, i: u64) -> u8 {
        ((self.words[(i >> 4) as usize] >> ((i & 15) * 4)) & 15) as u8
    }

    /// Hints the CPU to load entry `i`.
    #[inline(always)]
    pub fn prefetch(self, i: u64) {
        prefetch_word(&self.words[(i >> 4) as usize]);
    }
}

/// A [`Encoding::Mod3`] table's entries; see [`NibbleView`].
#[derive(Copy, Clone, Debug)]
pub struct Mod3View<'a> {
    words: &'a [u64],
}

impl Mod3View<'_> {
    #[inline]
    pub fn get(self, i: u64) -> u8 {
        ((self.words[(i >> 5) as usize] >> ((i & 31) * 2)) & 3) as u8
    }

    /// Hints the CPU to load entry `i`.
    #[inline(always)]
    pub fn prefetch(self, i: u64) {
        prefetch_word(&self.words[(i >> 5) as usize]);
    }
}

/// A [`Encoding::Window`] table's entries; see [`NibbleView`].
#[derive(Copy, Clone, Debug)]
pub struct WindowView<'a> {
    words: &'a [u64],
    base: u8,
}

impl WindowView<'_> {
    /// The stored value (see [`Encoding::Window`]).
    #[inline(always)]
    pub fn get(self, i: u64) -> u8 {
        ((self.words[(i >> 5) as usize] >> ((i & 31) * 2)) & 3) as u8
    }

    /// A lower bound on the distance: exact when it is above the window's base, and
    /// 0 when the distance is at most the base.
    #[inline(always)]
    pub fn bound(self, i: u64) -> u8 {
        let v = self.get(i);
        if v == 0 { 0 } else { self.base + v }
    }

    /// Whether the distance may be at most `d`: `false` proves it is more. Exact for
    /// `d` from the base to `base + 2`.
    #[inline(always)]
    pub fn within(self, i: u64, d: u8) -> bool {
        self.get(i) <= d.saturating_sub(self.base)
    }

    pub fn base(self) -> u8 {
        self.base
    }

    /// Hints the CPU to load entry `i`.
    #[inline(always)]
    pub fn prefetch(self, i: u64) {
        prefetch_word(&self.words[(i >> 5) as usize]);
    }
}

/// Hints the CPU to load the cache line holding `w`.
#[inline(always)]
pub(crate) fn prefetch_word(w: &u64) {
    prefetch(w);
}

/// Hints the CPU to load the cache line where `w` starts.
#[inline(always)]
pub(crate) fn prefetch<T>(w: &T) {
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

/// Options for [`build`].
#[derive(Clone, Copy)]
pub struct BuildOptions<'a> {
    /// Worker threads (at least 1).
    pub threads: usize,
    /// Called after each layer with (distance, entries at that distance).
    pub progress: Option<&'a (dyn Fn(u8, u64) + Sync)>,
    /// Called by [`TableStore`](crate::store::TableStore) as it starts on each table.
    pub on_table: Option<&'a (dyn Fn(TableEvent<'_>) + Sync)>,
}

/// A [`TableStore`](crate::store::TableStore) starting on a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableEvent<'a> {
    /// The file name of the table.
    pub name: &'a str,
    /// Built because no valid file was found (it is then saved), rather than loaded.
    pub building: bool,
}

impl BuildOptions<'_> {
    pub(crate) fn report(&self, name: &str, building: bool) {
        if let Some(f) = self.on_table {
            f(TableEvent { name, building });
        }
    }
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
            on_table: None,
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
    if let Encoding::Window { base } = encoding {
        return build(coord, moves, Encoding::Nibble, options).to_window(base);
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
        if encoding == Encoding::Nibble && depth + 1 == encoding.unreached() {
            break; // capped: the rest is more than `depth` away
        }
        let current = encoding.encode(depth);
        let next = encoding.encode(depth + 1);
        let layer = layers[depth as usize];
        let unreached = size - reached;

        // Push expands every entry of the layer; pull checks neighbors of every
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
    let beyond = size - reached;
    DepthTable::from_parts(encoding, size, Words::Owned(words.into()), layers, beyond)
}

/// Where push finds the current layer.
#[derive(Copy, Clone)]
enum Source<'a> {
    List(&'a [u64]),
    /// Every entry whose value is `current`. With [`Encoding::Mod3`] this includes
    /// entries three layers back, whose neighbors are all reached; expanding them is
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
    fn window_bounds_the_distance() {
        let h1 = stabilizing_moves(&K4Orientation);
        let exact = build(
            &C3Orientation,
            &h1,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        let base = 4;
        let w = build(
            &C3Orientation,
            &h1,
            Encoding::Window { base },
            BuildOptions::default(),
        );
        assert_eq!(w.encoding(), Encoding::Window { base });
        let v = w.window().unwrap();
        for i in 0..C3Orientation.size() {
            let d = exact.get(i);
            let b = v.bound(i);
            assert!(b <= d);
            if d > base && d <= base + 3 {
                assert_eq!(b, d);
            }
            for limit in base..=base + 2 {
                assert_eq!(v.within(i, limit), d <= limit, "entry {i}, limit {limit}");
            }
            for limit in 0..15 {
                assert!(d > limit || v.within(i, limit));
            }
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
                ..BuildOptions::default()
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
    fn decode_neighbor() {
        for parent in 1..20u8 {
            for d in [parent - 1, parent, parent + 1] {
                assert_eq!(DepthTable::decode_neighbor(parent, d % 3), d);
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
