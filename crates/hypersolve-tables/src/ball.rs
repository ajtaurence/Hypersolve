//! An exact ball: every state within a radius of solved, with its distance.
//!
//! The solvers use smaller tables; the tests check them against this one.
//!
//! States are stored whole in an open-addressing table of 128-bit slots. Byte 15 of a
//! normalized state is constant (piece LDBO at home), so a slot keeps the distance there,
//! with bit 7 marking the slot as occupied.

use hypersolve_core::{Cube, Move};

const LOW120: u128 = (1 << 120) - 1;
/// Byte 15 of every normalized state.
const FIXED_TOP: u128 = 0x0f;
const OCCUPIED: u128 = 0x80;

/// The states within `radius` of solved under some moves, and their distances.
pub struct ExactBall {
    slots: Box<[u128]>,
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
        ExactBall {
            slots: b.slots,
            radius,
            layers: layers.into(),
        }
    }

    /// The distance of `c` if it is within the radius.
    #[inline]
    pub fn get(&self, c: &Cube) -> Option<u8> {
        let key = c.to_u128() & LOW120;
        let mask = self.slots.len() - 1;
        let mut i = slot_of(key, mask);
        loop {
            let s = self.slots[i];
            if s == 0 {
                return None;
            }
            if s & LOW120 == key {
                return Some((s >> 120) as u8 & 0x7f);
            }
            i = (i + 1) & mask;
        }
    }

    pub fn radius(&self) -> u8 {
        self.radius
    }

    /// Number of states at each distance.
    pub fn layers(&self) -> &[u64] {
        &self.layers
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
        // neighbors differ by at most one.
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
    }
}
