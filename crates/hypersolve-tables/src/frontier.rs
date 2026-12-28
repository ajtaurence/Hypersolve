//! A symmetry-reduced sphere made to be read in order, not probed: the keys of every
//! class at one distance from solved, sorted and stored as gaps of about a byte each.
//!
//! A search that wants to know which of its leaves are at that distance collects their
//! keys, sorts them, and merges them with the file ([`Reader::merge`]). Nothing is
//! looked up at random, so the file can stay on disk, and a much larger sphere is
//! practical than a hash table in memory allows.
//!
//! A key is a class's hash ([`Cube::class_hash`]), cut to a *partition* (its top
//! [`PARTITION_BITS`] bits) and an *offset* within it. Offsets are spread so that one
//! in about [`GAP`] belongs to the sphere: a state that isn't in the sphere is
//! reported anyway with that probability, so hits must be verified, and a miss is a
//! proof. Some classes nearer to solved are included too, which is harmless.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hypersolve_core::{Cube, Move};

use crate::class_ball::{self, LAYERS, class_key, parallel_chunks};
use crate::file::{FileError, Header, Kind, N_PARAMS, Writer, open};

pub const PARTITION_BITS: u32 = 12;
pub const PARTITIONS: usize = 1 << PARTITION_BITS;
/// Offsets per class: the rate of false hits is one over this.
pub const GAP: u64 = 100;

/// A sphere of classes in a file.
#[derive(Debug)]
pub struct Frontier {
    path: PathBuf,
    radius: u8,
    width: u64,
    len: u64,
    /// Where each partition starts in the file, and where the last ends.
    index: Box<[u64]>,
}

fn width_for(radius: u8) -> u64 {
    let width = (LAYERS[radius as usize] * GAP)
        .div_ceil(PARTITIONS as u64)
        .next_multiple_of(20 * GAP);
    assert!(width < 1 << 32, "offsets are built as 32-bit numbers");
    width
}

/// The partition and offset of a class key.
#[inline(always)]
pub fn split(key: u64, width: u64) -> (usize, u64) {
    let offset = (u128::from(key << PARTITION_BITS) * u128::from(width)) >> 64;
    ((key >> (64 - PARTITION_BITS)) as usize, offset as u64)
}

/// Bytes to keep free on disk to build the sphere of radius 7, besides the file's:
/// the layer before it, and the pieces being rewritten.
const BUILD_EXTRA: u64 = 3_800_000_000;

/// Told how far a build is, from 0 to 1; returns whether to go on.
pub type Progress<'a> = &'a (dyn Fn(f64) -> bool + Sync);

/// Merges sorted `new` offsets into `old` gaps, without repeats. Returns the gaps and
/// how many offsets there are.
fn merge_gaps(old: &[u8], new: &[u32], out: &mut Vec<u8>) -> u64 {
    out.clear();
    let (mut last, mut len) = (0u64, 0);
    let mut put = |offset: u64| {
        let mut gap = offset - last;
        while gap >= 255 {
            out.push(255);
            gap -= 255;
        }
        out.push(gap as u8);
        last = offset;
        len += 1;
    };
    let mut new = new.iter().map(|&o| u64::from(o)).peekable();
    let mut at = 0u64;
    for &b in old {
        at += u64::from(b);
        if b == 255 {
            continue;
        }
        while let Some(o) = new.next_if(|&o| o < at) {
            put(o);
        }
        new.next_if_eq(&at);
        put(at);
    }
    new.for_each(&mut put);
    len
}

/// Partitions whose sorted gaps share a file during a build.
const GROUP: usize = 64;
/// Offsets are collected in chunks, one list of chunks for each partition.
const CHUNK: usize = 512;

/// The sphere so far, during a build: a file for each group of partitions, rewritten
/// each time a batch of offsets is merged into it.
struct Runs {
    dir: PathBuf,
    /// Bytes and offsets of each partition.
    groups: Vec<Mutex<[(usize, u64); GROUP]>>,
}

impl Runs {
    fn path(&self, group: usize) -> PathBuf {
        self.dir.join(format!("run{group}"))
    }

    /// Merges a batch (each thread's chunks for each partition) into group `g`.
    fn merge(&self, g: usize, batch: &[Vec<Vec<Vec<u32>>>]) -> std::io::Result<()> {
        let mut sizes = self.groups[g].lock().unwrap();
        let path = self.path(g);
        let mut old = match File::open(&path) {
            Ok(f) => Some(BufReader::with_capacity(1 << 20, f)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let rewritten = path.with_extension("new");
        let mut file = BufWriter::with_capacity(1 << 20, File::create(&rewritten)?);
        let (mut offsets, mut before, mut after) = (Vec::new(), Vec::new(), Vec::new());
        for (i, size) in sizes.iter_mut().enumerate() {
            offsets.clear();
            for chunk in batch.iter().flat_map(|b| &b[g * GROUP + i]) {
                offsets.extend_from_slice(chunk);
            }
            offsets.sort_unstable();
            offsets.dedup();
            before.resize(size.0, 0);
            if let Some(old) = &mut old {
                old.read_exact(&mut before)?;
            }
            let len = merge_gaps(&before, &offsets, &mut after);
            file.write_all(&after)?;
            *size = (after.len(), len);
        }
        file.into_inner().map_err(|e| e.into_error())?;
        std::fs::rename(rewritten, path)
    }
}

/// Where a build keeps its files: a directory next to the result, locked while in use
/// and deleted afterwards.
struct WorkDir {
    path: PathBuf,
    _lock: File,
}

impl WorkDir {
    fn path_for(result: &Path) -> PathBuf {
        result.with_extension("build")
    }

    /// Takes over the directory; an error if another build is using it.
    fn lock(result: &Path) -> std::io::Result<WorkDir> {
        let path = WorkDir::path_for(result);
        std::fs::create_dir_all(&path)?;
        let lock = File::create(path.join("lock"))?;
        lock.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => std::io::Error::other("already being built"),
            std::fs::TryLockError::Error(e) => e,
        })?;
        Ok(WorkDir { path, _lock: lock })
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Deletes what a build of `path` left behind if its process was killed.
pub fn clean(path: &Path) {
    if WorkDir::path_for(path).exists() {
        drop(WorkDir::lock(path));
    }
}

impl Frontier {
    /// Builds the sphere of `radius` (3 to 7) and saves it to `path`, collecting offsets
    /// in about `memory` bytes; with less, what is on disk is rewritten more often. If
    /// `progress` says to stop, the error is [`FileError::Canceled`].
    pub fn build(
        path: &Path,
        radius: u8,
        memory: usize,
        progress: Progress<'_>,
    ) -> Result<Frontier, FileError> {
        assert!((3..=class_ball::MAX_RADIUS).contains(&radius));
        let work = WorkDir::lock(path)?;
        let moves: Vec<Move> = Move::all().collect();
        // Shares of the time, measured at radius 7.
        let previous =
            PreviousLayer::build(&work.path, radius - 1, &moves, &|f| progress(0.08 * f))?;
        let (states, _) = previous.map.as_chunks::<16>();
        let width = width_for(radius);
        let threads = class_ball::threads();
        let limit = memory / (CHUNK * 4);
        let runs = Runs {
            dir: work.path.clone(),
            groups: (0..PARTITIONS / GROUP)
                .map(|_| Mutex::new([(0, 0); GROUP]))
                .collect(),
        };

        let blocks: Vec<_> = states.chunks(256).collect();
        let next = AtomicUsize::new(0);
        let canceled = AtomicBool::new(false);
        let done = |n: usize| 0.08 + 0.88 * n.min(blocks.len()) as f64 / blocks.len() as f64;
        while next.load(Ordering::Relaxed) < blocks.len() {
            let chunks = AtomicUsize::new(0);
            let collect = || {
                let mut lists: Vec<Vec<Vec<u32>>> = vec![Vec::new(); PARTITIONS];
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(block) = blocks.get(n) else {
                        break;
                    };
                    for x in *block {
                        let c = Cube::from_bytes(*x).expect("a state we wrote");
                        for c in [c, c.inverse()] {
                            for &m in &moves {
                                let (p, offset) = split(class_key(&c.apply(m)), width);
                                let list = &mut lists[p];
                                if list.last().is_none_or(|c| c.len() == CHUNK) {
                                    list.push(Vec::with_capacity(CHUNK));
                                    chunks.fetch_add(1, Ordering::Relaxed);
                                }
                                list.last_mut().expect("just added").push(offset as u32);
                            }
                        }
                    }
                    if !progress(done(n)) {
                        canceled.store(true, Ordering::Relaxed);
                    }
                    if canceled.load(Ordering::Relaxed) || chunks.load(Ordering::Relaxed) >= limit {
                        break;
                    }
                }
                lists
            };
            let batch: Vec<_> = std::thread::scope(|s| {
                let handles: Vec<_> = (0..threads).map(|_| s.spawn(collect)).collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("a build thread panicked"))
                    .collect()
            });
            if canceled.load(Ordering::Relaxed) {
                return Err(FileError::Canceled);
            }
            let group = AtomicUsize::new(0);
            std::thread::scope(|s| {
                let merge = || {
                    loop {
                        let g = group.fetch_add(1, Ordering::Relaxed);
                        if g >= runs.groups.len() {
                            return Ok(());
                        }
                        if !progress(done(next.load(Ordering::Relaxed))) {
                            return Err(FileError::Canceled);
                        }
                        runs.merge(g, &batch)?;
                    }
                };
                let handles: Vec<_> = (0..threads).map(|_| s.spawn(merge)).collect();
                handles
                    .into_iter()
                    .try_for_each(|h| h.join().expect("a build thread panicked"))
            })?;
        }
        drop(previous);

        // One file of all the runs, deleting them on the way.
        let whole = work.path.join("whole");
        let mut writer = Writer::create(&whole)?;
        let mut index = vec![0u64];
        let mut len = 0;
        let mut buffer = vec![0; 4 << 20];
        for (g, sizes) in runs.groups.iter().enumerate() {
            if !progress(0.96 + 0.04 * g as f64 / runs.groups.len() as f64) {
                return Err(FileError::Canceled);
            }
            let mut file = File::open(runs.path(g))?;
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                writer.write(&buffer[..n])?;
            }
            std::fs::remove_file(runs.path(g))?;
            for &(bytes, n) in sizes.lock().unwrap().iter() {
                index.push(index.last().unwrap() + bytes as u64);
                len += n;
            }
        }
        let tail: Vec<u8> = index.iter().flat_map(|o| o.to_le_bytes()).collect();
        writer.write(&tail)?;
        let mut params = [0; N_PARAMS];
        params[..3].copy_from_slice(&[u64::from(radius), width, len]);
        writer.finish(Header {
            kind: Kind::Frontier,
            name: "frontier".to_owned(),
            fingerprint: class_ball::fingerprint(),
            params,
            payload_len: 0,
            payload_hash: 0,
        })?;
        std::fs::rename(whole, path)?;
        Frontier::load(path, false)
    }

    /// Bytes of the file for `radius`, about.
    pub fn bytes_for(radius: u8) -> u64 {
        LAYERS[radius as usize] * 109 / 100
    }

    /// Bytes of free disk space a build of radius 7 needs, about.
    pub fn build_space() -> u64 {
        Frontier::bytes_for(class_ball::MAX_RADIUS) + BUILD_EXTRA
    }

    /// Opens a file written by [`Frontier::build`].
    pub fn load(path: &Path, verify: bool) -> Result<Frontier, FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        if h.kind != Kind::Frontier || h.fingerprint != class_ball::fingerprint() {
            return Err(FileError::Mismatch(
                "not a frontier for these moves".to_owned(),
            ));
        }
        let payload = m.payload();
        let tail = (PARTITIONS + 1) * 8;
        if payload.len() < tail {
            return Err(FileError::CorruptHeader);
        }
        let start = crate::file::HEADER_LEN as u64;
        let index: Box<[u64]> = payload[payload.len() - tail..]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&b| start + u64::from_le_bytes(b))
            .collect();
        if !index.is_sorted() || index[PARTITIONS] != start + (payload.len() - tail) as u64 {
            return Err(FileError::CorruptHeader);
        }
        Ok(Frontier {
            path: path.to_owned(),
            radius: h.params[0] as u8,
            width: h.params[1],
            len: h.params[2],
            index,
        })
    }

    pub fn radius(&self) -> u8 {
        self.radius
    }

    /// Classes stored (with a few nearer ones, and less the few that share an offset).
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn bytes(&self) -> u64 {
        self.index[PARTITIONS] - self.index[0]
    }

    /// The partition and offset of a state's class.
    #[inline(always)]
    pub fn locate(&self, c: &Cube) -> (usize, u64) {
        split(class_key(c), self.width)
    }

    /// A handle for one thread to read partitions with.
    pub fn reader(&self) -> std::io::Result<Reader<'_>> {
        Ok(Reader {
            frontier: self,
            file: File::open(&self.path)?,
            bytes: Vec::new(),
        })
    }
}

/// Reads partitions of a [`Frontier`].
#[derive(Debug)]
pub struct Reader<'a> {
    frontier: &'a Frontier,
    file: File,
    bytes: Vec<u8>,
}

impl Reader<'_> {
    /// Calls `hit` with each of `entries` whose offset is in the partition. An entry
    /// has its offset in the bits from `shift` up, and entries are sorted.
    pub fn merge(
        &mut self,
        partition: usize,
        entries: &[u64],
        shift: u32,
        mut hit: impl FnMut(u64),
    ) -> std::io::Result<()> {
        let (start, end) = (
            self.frontier.index[partition],
            self.frontier.index[partition + 1],
        );
        self.bytes.resize((end - start) as usize, 0);
        self.file.seek(SeekFrom::Start(start))?;
        self.file.read_exact(&mut self.bytes)?;
        let mut left = entries.iter().copied();
        let Some(mut e) = left.next() else {
            return Ok(());
        };
        let mut offset = 0u64;
        for &b in &self.bytes {
            offset += u64::from(b);
            if b == 255 || e >> shift > offset {
                continue;
            }
            loop {
                if e >> shift == offset {
                    hit(e);
                } else if e >> shift > offset {
                    break;
                }
                match left.next() {
                    Some(n) => e = n,
                    None => return Ok(()),
                }
            }
        }
        Ok(())
    }
}

/// The representatives of the layer before the sphere, 16 bytes each, in a file so that
/// they don't take memory from the build. Deleted when dropped.
struct PreviousLayer {
    path: PathBuf,
    map: memmap2::Mmap,
}

impl PreviousLayer {
    fn build(
        dir: &Path,
        distance: u8,
        moves: &[Move],
        progress: Progress<'_>,
    ) -> Result<PreviousLayer, FileError> {
        let path = dir.join("layer");
        let mut file = BufWriter::with_capacity(1 << 20, File::create(&path)?);
        let layers = class_ball::exact_layers(usize::from(distance), moves);
        let last = &layers[usize::from(distance) - 1];
        // A share of the candidates at a time, by their hash.
        let parts = (last.len() as u64 * 2 * 92 * 16).div_ceil(700 << 20).max(1);
        for part in 0..parts {
            if !progress(part as f64 / parts as f64) {
                return Err(FileError::Canceled);
            }
            let found = Mutex::new(Vec::new());
            parallel_chunks(last.len(), |r| {
                let mut out: Vec<u128> = Vec::new();
                for &x in &last[r] {
                    let c = Cube::from_bytes(x.to_le_bytes()).expect("a state we made");
                    class_ball::neighbors(&c, moves, |n| {
                        let x = n.to_u128();
                        if class_ball::hash128(x) % parts == part {
                            out.push(x);
                        }
                    });
                }
                out.sort_unstable();
                out.dedup();
                found.lock().unwrap().push(out);
            });
            let mut all = Vec::new();
            for mut v in found.into_inner().unwrap() {
                all.append(&mut v);
            }
            all.sort_unstable();
            all.dedup();
            let nearer = &layers[usize::from(distance).saturating_sub(2)..];
            for x in all {
                if nearer.iter().all(|l| l.binary_search(&x).is_err()) {
                    file.write_all(&x.to_le_bytes())?;
                }
            }
        }
        let file = file.into_inner().map_err(|e| e.into_error())?;
        drop(file);
        let file = File::open(&path)?;
        // SAFETY: read-only, and the file is ours alone (its directory is locked).
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Ok(PreviousLayer { path, map })
    }
}

impl Drop for PreviousLayer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class_ball::ClassBall;

    #[test]
    fn frontier_holds_the_sphere() {
        let dir = std::env::temp_dir().join(format!("hstab-frontier-{}", std::process::id()));
        let path = dir.join("f.hstab");
        // Little enough memory for several batches.
        let f = Frontier::build(&path, 5, 1 << 20, &|_| true).unwrap();
        assert!(Frontier::load(&path, true).is_ok());
        assert!(f.len() >= LAYERS[5] * 98 / 100 && f.len() < LAYERS[5] * 11 / 10);

        // One batch gives the same file, and canceling leaves nothing.
        let other = dir.join("g.hstab");
        Frontier::build(&other, 5, 1 << 30, &|_| true).unwrap();
        assert!(std::fs::read(&path).unwrap() == std::fs::read(&other).unwrap());
        std::fs::remove_file(&other).unwrap();
        let r = Frontier::build(&other, 5, 1 << 20, &|f| f < 0.5);
        assert!(matches!(r, Err(FileError::Canceled)));
        std::fs::create_dir(WorkDir::path_for(&other)).unwrap();
        clean(&other);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        // Entries: random walks, with their number below the offset.
        let ball = ClassBall::build(5);
        let moves: Vec<Move> = Move::all().collect();
        let mut x = 7u64;
        let states: Vec<Cube> = (0..60_000)
            .map(|i| {
                let mut c = Cube::SOLVED;
                for _ in 0..[5, 5, 5, 9][i % 4] {
                    x = x
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    c = c.apply(moves[(x >> 33) as usize % 92]);
                }
                c
            })
            .collect();
        let mut parts = vec![Vec::new(); PARTITIONS];
        for (i, c) in states.iter().enumerate() {
            let (p, offset) = f.locate(c);
            parts[p].push(offset << 20 | i as u64);
        }
        let mut hit = vec![false; states.len()];
        let mut reader = f.reader().unwrap();
        for (p, entries) in parts.iter_mut().enumerate() {
            entries.sort_unstable();
            reader
                .merge(p, entries, 20, |e| hit[e as usize & 0xfffff] = true)
                .unwrap();
        }
        let (mut far, mut wrong) = (0, 0);
        for (c, hit) in states.iter().zip(hit) {
            match ball.get(c) {
                Some(5) => assert!(hit),
                None => {
                    far += 1;
                    wrong += u32::from(hit);
                }
                _ => {}
            }
        }
        assert!(far > 10_000 && wrong < far / 50, "{wrong} of {far}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
