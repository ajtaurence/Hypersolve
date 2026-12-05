//! An exact ball: every state within a radius of solved, with its distance.
//!
//! An IDA* node with `r` or fewer moves left needs no heuristic: the ball says
//! whether it can still be solved in time. The search then stops `r` levels short of
//! its depth, and solutions are completed by walking down the ball's distances.
//!
//! States are stored whole (not symmetry-reduced) in an open-addressing table of
//! 128-bit slots. Byte 15 of a normalized state is constant (piece LDBO at home), so
//! a slot keeps the distance there, with bit 7 marking the slot as occupied.

use hypersolve_core::{Cube, Move};
use xxhash_rust::xxh3::xxh3_64;

use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};
use crate::table::Words;

const LOW120: u128 = (1 << 120) - 1;
/// Byte 15 of every normalized state.
const FIXED_TOP: u128 = 0x0f;
const OCCUPIED: u128 = 0x80;

/// The states within `radius` of solved under some moves, and their distances.
pub struct ExactBall {
    /// Two words per slot: low then high half of the tagged state.
    slots: Words,
    mask: usize,
    radius: u8,
    layers: Box<[u64]>,
}

impl std::fmt::Debug for ExactBall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExactBall")
            .field("radius", &self.radius)
            .field("layers", &self.layers)
            .finish()
    }
}

#[inline(always)]
fn slot_of(key: u128, mask: usize) -> usize {
    let h = (key as u64 ^ ((key >> 64) as u64).rotate_left(29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (h ^ h >> 31) as usize & mask
}

/// A growable table used while building.
struct Builder {
    slots: Box<[u128]>,
    len: usize,
}

impl Builder {
    fn with_capacity(n: usize) -> Builder {
        let size = (n * 10 / 7).next_power_of_two().max(16);
        Builder {
            slots: vec![0; size].into_boxed_slice(),
            len: 0,
        }
    }

    /// Inserts `key` (top byte cleared) at `distance` unless present; returns whether
    /// it was new.
    fn insert(&mut self, key: u128, distance: u8) -> bool {
        if (self.len + 1) * 10 > self.slots.len() * 7 {
            self.grow();
        }
        let mask = self.slots.len() - 1;
        let mut i = slot_of(key, mask);
        loop {
            let s = self.slots[i];
            if s == 0 {
                self.slots[i] = key | (OCCUPIED | u128::from(distance)) << 120;
                self.len += 1;
                return true;
            }
            if s & LOW120 == key {
                return false;
            }
            i = (i + 1) & mask;
        }
    }

    fn grow(&mut self) {
        self.rehash(self.slots.len() * 2);
    }

    /// Rehashes into the smallest table at most 80% full (the radius-4 ball: 2^25
    /// slots, 71% full, 512 MiB).
    fn compact(&mut self) {
        let size = (self.len * 5 / 4 + 1).next_power_of_two();
        if size < self.slots.len() {
            self.rehash(size);
        }
    }

    fn rehash(&mut self, size: usize) {
        let old = std::mem::replace(&mut self.slots, vec![0; size].into_boxed_slice());
        let mask = self.slots.len() - 1;
        for s in old.into_iter().filter(|&s| s != 0) {
            let mut i = slot_of(s & LOW120, mask);
            while self.slots[i] != 0 {
                i = (i + 1) & mask;
            }
            self.slots[i] = s;
        }
    }
}

impl ExactBall {
    /// Breadth-first search from solved to `radius` under `moves`.
    pub fn build(moves: &[Move], radius: u8) -> ExactBall {
        let mut b = Builder::with_capacity(1 << 10);
        let key = |c: &Cube| {
            let x = c.to_u128();
            debug_assert_eq!(x >> 120, FIXED_TOP, "normalized states end in LDBO");
            x & LOW120
        };
        b.insert(key(&Cube::SOLVED), 0);
        let mut layers = vec![1u64];
        let mut frontier = vec![Cube::SOLVED];
        for d in 1..=radius {
            let mut next = Vec::new();
            for c in &frontier {
                for &m in moves {
                    let child = c.apply(m);
                    if b.insert(key(&child), d) {
                        next.push(child);
                    }
                }
            }
            layers.push(next.len() as u64);
            frontier = next;
        }
        b.compact();
        let words = b
            .slots
            .iter()
            .flat_map(|&s| [s as u64, (s >> 64) as u64])
            .collect();
        ExactBall {
            mask: b.slots.len() - 1,
            slots: Words::Owned(words),
            radius,
            layers: layers.into(),
        }
    }

    /// The distance of `c` if it is within the radius.
    #[inline]
    pub fn get(&self, c: &Cube) -> Option<u8> {
        let key = c.to_u128() & LOW120;
        let words = self.slots.as_slice();
        let mut i = slot_of(key, self.mask);
        loop {
            let s = u128::from(words[2 * i]) | u128::from(words[2 * i + 1]) << 64;
            if s == 0 {
                return None;
            }
            if s & LOW120 == key {
                return Some((s >> 120) as u8 & 0x7f);
            }
            i = (i + 1) & self.mask;
        }
    }

    /// Hints the CPU to load the first slot `c` would be in.
    #[inline(always)]
    pub fn prefetch(&self, c: &Cube) {
        let i = slot_of(c.to_u128() & LOW120, self.mask);
        crate::table::prefetch_word(&self.slots.as_slice()[2 * i]);
    }

    pub fn radius(&self) -> u8 {
        self.radius
    }

    /// Number of states at each distance.
    pub fn layers(&self) -> &[u64] {
        &self.layers
    }

    /// Number of states in the ball.
    pub fn len(&self) -> u64 {
        self.layers.iter().sum()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Bytes of slot data.
    pub fn bytes(&self) -> usize {
        (self.mask + 1) * 16
    }

    /// Copies the slots into memory backed by transparent huge pages where available.
    pub fn make_resident(&mut self) {
        self.slots = self.slots.resident();
    }

    fn fingerprint(moves: &[Move]) -> u64 {
        let mut data = Vec::new();
        for m in moves {
            data.push(m.index() as u8);
            data.extend_from_slice(&m.cube().bytes());
        }
        xxh3_64(&data)
    }

    /// Saves to `path`, tagged with `name` and the move set.
    pub fn save(&self, path: &std::path::Path, name: &str, moves: &[Move]) -> std::io::Result<()> {
        assert!(
            self.layers.len() + 3 <= N_PARAMS,
            "radius too large to record"
        );
        let mut params = [0u64; N_PARAMS];
        params[0] = u64::from(self.radius);
        params[1] = (self.mask + 1) as u64;
        params[2] = self.layers.len() as u64;
        params[3..3 + self.layers.len()].copy_from_slice(&self.layers);
        let header = Header {
            kind: Kind::ExactBall,
            name: name.to_owned(),
            fingerprint: Self::fingerprint(moves),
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

    /// Opens a file written by [`ExactBall::save`] for the same `name` and `moves`.
    pub fn load(
        path: &std::path::Path,
        name: &str,
        moves: &[Move],
        verify: bool,
    ) -> Result<ExactBall, FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        let mismatch = |why: &str| Err(FileError::Mismatch(why.to_owned()));
        if h.kind != Kind::ExactBall {
            return mismatch("not an exact ball");
        }
        if h.name != name {
            return mismatch(&format!("built for `{}`, not `{name}`", h.name));
        }
        if h.fingerprint != Self::fingerprint(moves) {
            return mismatch("built from different move definitions");
        }
        let (radius, n_slots, n_layers) = (h.params[0], h.params[1] as usize, h.params[2] as usize);
        if !n_slots.is_power_of_two()
            || n_layers + 3 > N_PARAMS
            || h.payload_len != n_slots as u64 * 16
        {
            return Err(FileError::CorruptHeader);
        }
        let len = 2 * n_slots;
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
        Ok(ExactBall {
            slots,
            mask: n_slots - 1,
            radius: radius as u8,
            layers: h.params[3..3 + n_layers].into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ball_matches_sphere_sizes_and_distances() {
        let all: Vec<Move> = Move::all().collect();
        let ball = ExactBall::build(&all, 3);
        assert_eq!(ball.layers(), [1, 92, 6150, 381_216]);
        assert_eq!(ball.get(&Cube::SOLVED), Some(0));
        let mut c = Cube::SOLVED;
        // A random walk: the ball's distance never exceeds the walk length, and
        // neighbours differ by at most one.
        for (i, m) in all.iter().cycle().step_by(37).take(6).enumerate() {
            let next = c.apply(*m);
            match (ball.get(&c), ball.get(&next)) {
                (Some(a), Some(b)) => assert!(a.abs_diff(b) <= 1),
                (Some(a), None) => assert_eq!(a, 3),
                (None, Some(b)) => assert_eq!(b, 3),
                (None, None) => assert!(i >= 3),
            }
            c = next;
        }
        let path = std::env::temp_dir().join(format!("hs-ball-{}.hstab", std::process::id()));
        ball.save(&path, "ball", &all).unwrap();
        let mut loaded = ExactBall::load(&path, "ball", &all, true).unwrap();
        loaded.make_resident();
        assert_eq!(loaded.layers(), ball.layers());
        for m in &all {
            assert_eq!(
                loaded.get(&m.cube().apply(all[5])),
                ball.get(&m.cube().apply(all[5]))
            );
        }
        assert!(ExactBall::load(&path, "ball", &all[1..], true).is_err());
        std::fs::remove_file(&path).unwrap();
    }
}
