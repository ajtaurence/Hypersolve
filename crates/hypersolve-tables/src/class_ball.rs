//! A symmetry-reduced ball: every class of states (under the 384 frames and
//! inversion, see [`Cube::representative`]) within a radius of solved under all 92
//! moves, with its distance.
//!
//! Classes are stored as 29-bit tags of a hash of their representative, with the
//! distance in the low 3 bits of a 32-bit slot, in buckets of 16 slots (one cache
//! line) with linear probing between buckets. Tags make lookups approximate in one
//! direction only:
//!
//! - A state in the ball is always found, at a distance no more than its own. When
//!   two classes share a bucket chain and a tag, the first slot wins, and slots are
//!   filled in order of distance.
//! - A state outside the ball is reported as inside with probability about
//!   `2^-29` per slot compared. Searches must verify what they find (the optimal
//!   solver checks every solution it completes), and a miss is always a proof.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::thread;

use hypersolve_core::{Cube, Move};
use xxhash_rust::xxh3::xxh3_64;

use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};
use crate::filter::hash128;
use crate::table::Words;

/// Slots per bucket (64 bytes).
const BUCKET: usize = 16;
/// Largest radius whose distances fit in a slot.
pub const MAX_RADIUS: u8 = 7;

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

/// The key of a state's class: a hash of its representative.
#[inline(always)]
pub fn class_key(c: &Cube) -> u64 {
    hash128(c.representative().to_u128())
}

#[inline(always)]
fn bucket_of(key: u64, buckets: usize) -> usize {
    (((key >> 32) * buckets as u64) >> 32) as usize
}

#[inline(always)]
fn tag_of(key: u64) -> u32 {
    // Bits 3..32: the builder keeps the distance in bits 0..3.
    (key as u32 >> 3).max(1)
}

/// A concurrent table of whole keys used while building, so it can be compacted
/// into the tagged table once the size is known. A slot holds the key with its low
/// 3 bits replaced by the distance.
struct Builder {
    slots: Box<[AtomicU64]>,
    len: AtomicUsize,
}

impl Builder {
    fn new(capacity: usize) -> Builder {
        Builder {
            slots: (0..capacity.max(64)).map(|_| AtomicU64::new(0)).collect(),
            len: AtomicUsize::new(0),
        }
    }

    /// Inserts `key` at `distance` unless present; returns whether it was new.
    fn insert(&self, key: u64, distance: u8) -> bool {
        let high = (key & !7).max(8);
        let n = self.slots.len();
        let mut i = (((key >> 32) * n as u64) >> 32) as usize;
        loop {
            let s = self.slots[i].load(Ordering::Relaxed);
            if s == 0 {
                match self.slots[i].compare_exchange(
                    0,
                    high | u64::from(distance),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        let len = self.len.fetch_add(1, Ordering::Relaxed) + 1;
                        assert!(
                            len * 20 < n * 19,
                            "class ball build table full: the size estimate was too small"
                        );
                        return true;
                    }
                    Err(_) => continue,
                }
            }
            if s & !7 == high {
                return false;
            }
            i += 1;
            if i == n {
                i = 0;
            }
        }
    }
}

/// Runs `f` on chunks of `0..n` on all cores.
fn parallel_chunks(n: usize, f: impl Fn(std::ops::Range<usize>) + Sync) {
    let threads = thread::available_parallelism().map_or(1, |t| t.get());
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

/// The classes adjacent to `rep`'s class: neighbours of the representative and of
/// its inverse (the neighbours of `X⁻¹` are not those of `X`).
fn neighbours(rep: &Cube, moves: &[Move], mut f: impl FnMut(Cube)) {
    for c in [*rep, rep.inverse()] {
        for &m in moves {
            f(c.apply(m).representative());
        }
    }
}

impl ClassBall {
    /// Breadth-first search over classes from solved to `radius` (at most
    /// [`MAX_RADIUS`]) under all 92 moves, in parallel.
    pub fn build(radius: u8) -> ClassBall {
        assert!(radius <= MAX_RADIUS);
        let moves: Vec<Move> = Move::all().collect();
        // Exact layers of representatives, except the last.
        let mut layers: Vec<Vec<u128>> = vec![vec![Cube::SOLVED.representative().to_u128()]];
        for d in 1..radius as usize {
            let frontier = &layers[d - 1];
            let parts = std::sync::Mutex::new(Vec::new());
            parallel_chunks(frontier.len(), |r| {
                let mut out = Vec::new();
                for &x in &frontier[r] {
                    let c = Cube::from_bytes(x.to_le_bytes()).unwrap();
                    neighbours(&c, &moves, |n| out.push(n.to_u128()));
                }
                parts.lock().unwrap().push(out);
            });
            let mut next: Vec<u128> = parts.into_inner().unwrap().concat();
            next.sort_unstable();
            next.dedup();
            let previous: &[u128] = if d > 1 { &layers[d - 2] } else { &[] };
            next.retain(|x| {
                previous.binary_search(x).is_err() && frontier.binary_search(x).is_err()
            });
            layers.push(next);
        }

        // The last layer goes straight into a concurrent table, sized from the
        // growth so far.
        let last = layers.last().unwrap();
        let generated = last.len() * 2 * moves.len();
        let estimate = if layers.len() >= 2 {
            let prev = layers[layers.len() - 2].len();
            ((last.len() as f64).powi(2) / prev as f64 * 1.4) as usize
        } else {
            generated
        };
        let stored: usize = layers.iter().map(Vec::len).sum();
        let capacity = (stored + estimate.min(generated)) * 10 / 9 + 1024;
        let builder = Builder::new(capacity);
        let key = |x: u128| hash128(x);
        for (d, layer) in layers.iter().enumerate() {
            for &x in layer {
                builder.insert(key(x), d as u8);
            }
        }
        let mut counts: Vec<u64> = layers.iter().map(|l| l.len() as u64).collect();
        if radius > 0 {
            let new = AtomicUsize::new(0);
            parallel_chunks(last.len(), |r| {
                let mut n = 0;
                for &x in &last[r] {
                    let c = Cube::from_bytes(x.to_le_bytes()).unwrap();
                    neighbours(&c, &moves, |c| {
                        n += usize::from(builder.insert(key(c.to_u128()), radius));
                    });
                }
                new.fetch_add(n, Ordering::Relaxed);
            });
            counts.push(new.into_inner() as u64);
        }
        drop(layers);

        // Compact into tagged slots at most 85% full, in order of distance.
        let len = builder.len.load(Ordering::Relaxed);
        let buckets = (len * 20).div_ceil(17 * BUCKET).max(1);
        let slots: Vec<AtomicU32> = (0..buckets * BUCKET).map(|_| AtomicU32::new(0)).collect();
        let source = &builder.slots;
        for d in 0..=radius {
            parallel_chunks(source.len(), |r| {
                for s in &source[r] {
                    let s = s.load(Ordering::Relaxed);
                    if s != 0 && s & 7 == u64::from(d) {
                        insert_tagged(&slots, buckets, s, d);
                    }
                }
            });
        }
        drop(builder);
        let words = slots
            .chunks(2)
            .map(|p| {
                u64::from(p[0].load(Ordering::Relaxed))
                    | u64::from(p[1].load(Ordering::Relaxed)) << 32
            })
            .collect();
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

    /// Ties a file to the move definitions and to the representative function (the
    /// representatives of some fixed states), so a changed key invalidates it.
    fn fingerprint() -> u64 {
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
            data.extend_from_slice(&c.representative().bytes());
        }
        xxh3_64(&data)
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
            fingerprint: Self::fingerprint(),
            params,
            payload_len: 0,
            payload_hash: 0,
        };
        let bytes: Vec<u8> = self
            .slots
            .as_slice()
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        write(path, header, &[&bytes])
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
        if h.fingerprint != Self::fingerprint() {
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

/// Inserts a builder slot into the tagged table unless its tag is already in the
/// chain.
fn insert_tagged(slots: &[AtomicU32], buckets: usize, key: u64, distance: u8) {
    let tag = tag_of(key);
    let value = tag << 3 | u32::from(distance);
    let mut i = bucket_of(key, buckets) * BUCKET;
    loop {
        let s = slots[i].load(Ordering::Relaxed);
        if s == 0 {
            match slots[i].compare_exchange(0, value, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return,
                Err(_) => continue,
            }
        }
        if s >> 3 == tag {
            return;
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

    #[test]
    fn class_ball_agrees_with_the_exact_ball() {
        let all: Vec<Move> = Move::all().collect();
        let exact = ExactBall::build(&all, 3);
        let ball = ClassBall::build(3);
        assert_eq!(ball.layers(), [1, 4, 39, 850]);
        // Every state of the exact ball has its distance; their neighbours outside
        // the exact ball are outside this one too (barring a tag collision).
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
            assert_eq!(ball.get(&c), exact.get(&c));
            for &m in &all {
                assert_eq!(ball.get(&c.apply(m)), exact.get(&c.apply(m)));
            }
        }
        let path = std::env::temp_dir().join(format!("hs-classes-{}.hstab", std::process::id()));
        ball.save(&path, "classes").unwrap();
        let mut loaded = ClassBall::load(&path, "classes", true).unwrap();
        loaded.make_resident();
        assert_eq!(loaded.layers(), ball.layers());
        for &m in &all {
            let c = m.cube().apply(all[7]).apply(all[50]);
            assert_eq!(loaded.get(&c), exact.get(&c));
        }
        assert!(ClassBall::load(&path, "other", true).is_err());
        std::fs::remove_file(&path).unwrap();
    }
}
