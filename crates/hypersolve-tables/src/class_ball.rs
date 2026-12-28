//! A symmetry-reduced ball: every class of states (under the 384 frames and
//! inversion, see [`Cube::representative`]) within a radius of solved under all 92
//! moves, with its distance.
//!
//! Classes are stored as 29-bit tags of their [`Cube::class_hash`], with the
//! distance in the low 3 bits of a 32-bit slot, in buckets of 16 slots (one cache
//! line) with linear probing between buckets. Tags make lookups approximate in one
//! direction only:
//!
//! - A state in the ball is always found, at a distance no more than its own. When
//!   two classes share a bucket chain and a tag, the first slot wins, and slots are
//!   filled in order of distance.
//!   A few classes near solved share a hash (286 of the 1.9 million within 5 moves).
//!   They are stored once, at the least distance.
//! - A state outside the ball is reported as inside with probability about
//!   `2^-29` per slot compared. Searches must verify what they find (the optimal
//!   solver checks every solution it completes), and a miss is always a proof.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::thread;

use hypersolve_core::{Cube, Move};
use xxhash_rust::xxh3::xxh3_64;

use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};
use crate::table::Words;

/// Slots per bucket (64 bytes).
const BUCKET: usize = 16;
/// Largest radius whose distances fit in a slot.
pub const MAX_RADIUS: u8 = 7;

/// Classes at each distance from solved. All but the last are counted; the last is
/// extrapolated from the growth of the layers (22, 40, 56, 60, then about 61 times).
pub(crate) const LAYERS: [u64; MAX_RADIUS as usize + 1] =
    [1, 4, 39, 850, 34_255, 1_911_901, 114_576_766, 7_000_000_000];

/// Buckets for the ball of `radius`, at most 85% full.
fn buckets_for(radius: u8) -> usize {
    let len: u64 = LAYERS[..=radius as usize].iter().sum();
    (len as usize * 20).div_ceil(17 * BUCKET)
}

/// The classes within a radius of solved and their distances.
pub struct ClassBall {
    /// Two 32-bit slots per word.
    slots: Words,
    buckets: usize,
    radius: u8,
    layers: Box<[u64]>,
}

impl std::fmt::Debug for ClassBall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClassBall")
            .field("radius", &self.radius)
            .field("layers", &self.layers)
            .field("buckets", &self.buckets)
            .finish()
    }
}

/// A hash of a representative.
#[inline]
pub(crate) fn hash128(x: u128) -> u64 {
    xxh3_64(&x.to_le_bytes())
}

/// The key of a state's class.
#[inline(always)]
pub fn class_key(c: &Cube) -> u64 {
    c.class_hash()
}

#[inline(always)]
fn bucket_of(key: u64, buckets: usize) -> usize {
    (((key >> 32) * buckets as u64) >> 32) as usize
}

#[inline(always)]
fn tag_of(key: u64) -> u32 {
    // Bits 3..32, independent of the bits that choose the bucket.
    (key as u32 >> 3).max(1)
}

pub(crate) fn threads() -> usize {
    thread::available_parallelism().map_or(1, |t| t.get())
}

/// Runs `f` on chunks of `0..n` on all cores.
pub(crate) fn parallel_chunks(n: usize, f: impl Fn(std::ops::Range<usize>) + Sync) {
    let threads = threads();
    let chunk = n.div_ceil(threads * 64).max(256);
    let next = AtomicUsize::new(0);
    thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let start = next.fetch_add(chunk, Ordering::Relaxed);
                    if start >= n {
                        break;
                    }
                    f(start..(start + chunk).min(n));
                }
            });
        }
    });
}

/// The classes adjacent to `rep`'s class: neighbors of the representative and of
/// its inverse (the neighbors of `X⁻¹` are not those of `X`).
pub(crate) fn neighbors(rep: &Cube, moves: &[Move], mut f: impl FnMut(Cube)) {
    for c in [*rep, rep.inverse()] {
        for &m in moves {
            f(c.apply(m).representative());
        }
    }
}

/// The representatives at each distance below `n` (at least at 0), sorted.
pub(crate) fn exact_layers(n: usize, moves: &[Move]) -> Vec<Vec<u128>> {
    let mut layers: Vec<Vec<u128>> = vec![vec![Cube::SOLVED.representative().to_u128()]];
    for d in 1..n {
        let frontier = &layers[d - 1];
        let parts = std::sync::Mutex::new(Vec::new());
        parallel_chunks(frontier.len(), |r| {
            let mut out = Vec::new();
            for &x in &frontier[r] {
                let c = Cube::from_bytes(x.to_le_bytes()).unwrap();
                neighbors(&c, moves, |n| out.push(n.to_u128()));
            }
            parts.lock().unwrap().push(out);
        });
        let mut next: Vec<u128> = parts.into_inner().unwrap().concat();
        next.sort_unstable();
        next.dedup();
        let previous: &[u128] = if d > 1 { &layers[d - 2] } else { &[] };
        next.retain(|x| previous.binary_search(x).is_err() && frontier.binary_search(x).is_err());
        layers.push(next);
    }
    layers
}

/// Ties a file to the move definitions and to the class keys of some fixed states, so a
/// changed key invalidates it.
pub(crate) fn fingerprint() -> u64 {
    let mut data = Vec::new();
    let moves: Vec<Move> = Move::all().collect();
    for m in &moves {
        data.extend_from_slice(&m.cube().bytes());
    }
    let mut c = Cube::SOLVED;
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    for _ in 0..256 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        c = c.apply(moves[(x % 92) as usize]);
        data.extend_from_slice(&c.bytes());
        data.extend_from_slice(&class_key(&c).to_le_bytes());
    }
    xxh3_64(&data)
}

impl ClassBall {
    /// Breadth-first search over classes from solved to `radius` (at most
    /// [`MAX_RADIUS`]) under all 92 moves, in parallel.
    pub fn build(radius: u8) -> ClassBall {
        assert!(radius <= MAX_RADIUS);
        let moves: Vec<Move> = Move::all().collect();
        let layers = exact_layers(radius.into(), &moves);

        // Everything goes straight into the tagged table, in order of distance, so
        // that a slot always has the least distance of the classes it stands for.
        // Counts can miss the rare classes that share a slot.
        let buckets = buckets_for(radius);
        let mut words = vec![0u64; buckets * BUCKET / 2].into_boxed_slice();
        let slots = as_slots(&mut words);
        let total = AtomicUsize::new(0);
        let mut counts = Vec::new();
        let mut layer = |d: u8, n: usize, insert: &(dyn Fn(usize) -> usize + Sync)| {
            let before = total.load(Ordering::Relaxed);
            parallel_chunks(n, |r| {
                let new: usize = r.map(insert).sum();
                let len = total.fetch_add(new, Ordering::Relaxed) + new;
                assert!(
                    len * 20 < slots.len() * 19,
                    "class ball full at distance {d}: the size estimate was too small"
                );
            });
            counts.push((total.load(Ordering::Relaxed) - before) as u64);
        };
        let insert = |c: &Cube, d| usize::from(insert_tagged(slots, buckets, class_key(c), d));
        let state = |x: u128| Cube::from_bytes(x.to_le_bytes()).unwrap();
        for (d, l) in layers.iter().enumerate() {
            layer(d as u8, l.len(), &|i| insert(&state(l[i]), d as u8));
        }
        if let (Some(last), true) = (layers.last(), radius > 0) {
            layer(radius, last.len(), &|i| {
                let c = state(last[i]);
                let from = [c, c.inverse()];
                let children = from.iter().flat_map(|c| moves.iter().map(|&m| c.apply(m)));
                children.map(|n| insert(&n, radius)).sum()
            });
        }
        ClassBall {
            slots: Words::Owned(words),
            buckets,
            radius,
            layers: counts.into(),
        }
    }

    /// The distance of `c`'s class, if it is within the radius (see the module docs
    /// for the rare false positives).
    #[inline]
    pub fn get(&self, c: &Cube) -> Option<u8> {
        self.get_key(class_key(c))
    }

    /// [`ClassBall::get`] by [`class_key`].
    #[inline]
    pub fn get_key(&self, key: u64) -> Option<u8> {
        let words = self.slots.as_slice();
        let tag = tag_of(key);
        let mut b = bucket_of(key, self.buckets);
        loop {
            for w in &words[b * BUCKET / 2..(b + 1) * BUCKET / 2] {
                for s in [*w as u32, (*w >> 32) as u32] {
                    if s == 0 {
                        return None;
                    }
                    if s >> 3 == tag {
                        return Some(s as u8 & 7);
                    }
                }
            }
            b += 1;
            if b == self.buckets {
                b = 0;
            }
        }
    }

    /// Hints the CPU to load the bucket of `key`.
    #[inline(always)]
    pub fn prefetch_key(&self, key: u64) {
        let b = bucket_of(key, self.buckets);
        crate::table::prefetch_word(&self.slots.as_slice()[b * BUCKET / 2]);
    }

    pub fn radius(&self) -> u8 {
        self.radius
    }

    /// Bytes of the table of `radius` (an estimate for [`MAX_RADIUS`]).
    pub fn bytes_for(radius: u8) -> usize {
        buckets_for(radius) * BUCKET * 4
    }

    /// Number of classes at each distance.
    pub fn layers(&self) -> &[u64] {
        &self.layers
    }

    /// Number of classes in the ball.
    pub fn len(&self) -> u64 {
        self.layers.iter().sum()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Bytes of slot data.
    pub fn bytes(&self) -> usize {
        self.buckets * BUCKET * 4
    }

    /// Copies the slots into memory backed by transparent huge pages where available.
    pub fn make_resident(&mut self) {
        self.slots = self.slots.resident();
    }

    /// Saves to `path`, tagged with `name`.
    pub fn save(&self, path: &std::path::Path, name: &str) -> std::io::Result<()> {
        assert!(self.layers.len() + 3 <= N_PARAMS);
        let mut params = [0u64; N_PARAMS];
        params[0] = u64::from(self.radius);
        params[1] = self.buckets as u64;
        params[2] = self.layers.len() as u64;
        params[3..3 + self.layers.len()].copy_from_slice(&self.layers);
        let header = Header {
            kind: Kind::ClassBall,
            name: name.to_owned(),
            fingerprint: fingerprint(),
            params,
            payload_len: 0,
            payload_hash: 0,
        };
        let words = self.slots.as_slice();
        let swapped: Vec<u8>;
        let bytes: &[u8] = if cfg!(target_endian = "little") {
            // SAFETY: u64 slices are valid byte slices of 8× the length.
            unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), words.len() * 8) }
        } else {
            swapped = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            &swapped
        };
        write(path, header, &[bytes])
    }

    /// Opens a file written by [`ClassBall::save`] for the same `name`.
    pub fn load(path: &std::path::Path, name: &str, verify: bool) -> Result<ClassBall, FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        let mismatch = |why: &str| Err(FileError::Mismatch(why.to_owned()));
        if h.kind != Kind::ClassBall {
            return mismatch("not a class ball");
        }
        if h.name != name {
            return mismatch(&format!("built for `{}`, not `{name}`", h.name));
        }
        if h.fingerprint != fingerprint() {
            return mismatch("built from different move or symmetry definitions");
        }
        let (radius, buckets, n_layers) = (h.params[0], h.params[1] as usize, h.params[2] as usize);
        if radius > u64::from(MAX_RADIUS)
            || buckets == 0
            || n_layers + 3 > N_PARAMS
            || h.payload_len != (buckets * BUCKET * 4) as u64
        {
            return Err(FileError::CorruptHeader);
        }
        let len = buckets * BUCKET / 2;
        let slots = if cfg!(target_endian = "little") {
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
        Ok(ClassBall {
            slots,
            buckets,
            radius: radius as u8,
            layers: h.params[3..3 + n_layers].into(),
        })
    }
}

/// The words' 32-bit halves, for filling from many threads.
fn as_slots(words: &mut [u64]) -> &[AtomicU32] {
    // SAFETY: the slice is borrowed mutably, so nothing else reads it meanwhile; a
    // u64 is two u32s, less strictly aligned, and AtomicU32 has u32's layout.
    unsafe {
        std::slice::from_raw_parts(
            words.as_mut_ptr().cast::<AtomicU32>().cast_const(),
            words.len() * 2,
        )
    }
}

/// Inserts a class unless its tag is already in the chain; returns whether it did.
fn insert_tagged(slots: &[AtomicU32], buckets: usize, key: u64, distance: u8) -> bool {
    let tag = tag_of(key);
    let value = tag << 3 | u32::from(distance);
    let mut i = bucket_of(key, buckets) * BUCKET;
    loop {
        // Low half first, whatever the byte order: see `get_key`.
        let slot = &slots[if cfg!(target_endian = "little") {
            i
        } else {
            i ^ 1
        }];
        let s = match slot.compare_exchange(0, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(s) => s,
        };
        if s >> 3 == tag {
            return false;
        }
        i += 1;
        if i == slots.len() {
            i = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ball::ExactBall;

    /// The sizes that tables are made with. Radius 6 takes 5 s in release.
    #[test]
    #[ignore = "slow without optimizations"]
    fn layer_sizes_are_right() {
        for radius in [0, 1, 5, 6] {
            let start = std::time::Instant::now();
            let ball = ClassBall::build(radius);
            println!("{radius}: {:?}, {} bytes", start.elapsed(), ball.bytes());
            assert_eq!(ball.bytes(), ClassBall::bytes_for(radius));
            for (&got, want) in ball.layers().iter().zip(LAYERS) {
                // A few classes share a slot.
                assert!(
                    got <= want && want - got <= want / 1_000 + 10,
                    "{got} {want}"
                );
            }
        }
    }

    #[test]
    fn class_ball_agrees_with_the_exact_ball() {
        let all: Vec<Move> = Move::all().collect();
        let exact = ExactBall::build(&all, 3);
        let ball = ClassBall::build(3);
        for (got, want) in ball.layers().iter().zip([1, 4, 39, 850]) {
            assert!(*got <= want && want - got <= want / 50 + 1, "{got} {want}");
        }
        // Classes that share a hash can be reported nearer than they are, but never
        // farther, and rarely.
        let (mut checked, mut nearer) = (0, 0);
        let mut check = |ball: &ClassBall, c: &Cube| {
            let far = |d: Option<u8>| d.unwrap_or(u8::MAX);
            let (got, want) = (far(ball.get(c)), far(exact.get(c)));
            assert!(got <= want);
            checked += 1;
            nearer += u32::from(got < want);
        };
        let mut c = Cube::SOLVED;
        let mut x = 7u64;
        for _ in 0..2000 {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let next = c.apply(all[(x >> 33) as usize % 92]);
            c = if exact.get(&next).is_some() {
                next
            } else {
                Cube::SOLVED
            };
            check(&ball, &c);
            for &m in &all {
                check(&ball, &c.apply(m));
            }
        }
        let path = std::env::temp_dir().join(format!("hs-classes-{}.hstab", std::process::id()));
        ball.save(&path, "classes").unwrap();
        let mut loaded = ClassBall::load(&path, "classes", true).unwrap();
        loaded.make_resident();
        assert_eq!(loaded.layers(), ball.layers());
        for &m in &all {
            let c = m.cube().apply(all[7]).apply(all[50]);
            check(&loaded, &c);
        }
        assert!(nearer * 50 < checked, "{nearer} of {checked}");
        assert!(ClassBall::load(&path, "other", true).is_err());
        std::fs::remove_file(&path).unwrap();
    }
}
