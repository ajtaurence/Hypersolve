//! The entries of a distance table that are near solved, in a hash small enough for
//! L2.
//!
//! A search that only asks "is this at most `limit`?" with a small limit rejects
//! nearly every probe, and a large table spends a cache miss on each rejection. A
//! [`NearTable`] holds only the entries at distance `limit` or less: the fast
//! solver's phase-3 roots have budgets of at most 7 for 99.6% of probes, and only
//! 29,140 of the 11M entries of the O-permutation × I-twist table are that close
//! (512 KB here, against 5.5 MB).
//!
//! Entries are found by a *key*: any value one-to-one with the rank on the states
//! probed, ideally cheaper to compute than the rank (for the phase-3 table, two
//! `pext` instructions instead of a Lehmer code).

use crate::table::{DepthTable, Encoding};

/// Entries of a [`DepthTable`] at distance at most `limit`, by open addressing.
#[derive(Clone, Debug)]
pub struct NearTable {
    /// `key << 4 | distance`, or [`EMPTY`].
    slots: Box<[u64]>,
    shift: u32,
    limit: u8,
}

const EMPTY: u64 = u64::MAX;

impl NearTable {
    /// The entries of `table` within `limit`, found by `key(rank)`, which must be
    /// below 2^60 and distinct for distinct ranks. Distances must be at most 14.
    pub fn new(table: &DepthTable, limit: u8, key: impl Fn(u64) -> u64) -> NearTable {
        assert!(limit < 15);
        assert!(
            table.encoding() == Encoding::Nibble,
            "residues aren't distances"
        );
        let near: Vec<(u64, u8)> = (0..table.size())
            .filter_map(|i| {
                let d = table.get(i);
                (d <= limit).then(|| (key(i), d))
            })
            .collect();
        assert!(near.iter().all(|&(k, _)| k < 1 << 60));
        // Load at most 1/2.
        let bits = (near.len() * 2)
            .next_power_of_two()
            .max(16)
            .trailing_zeros();
        let mut slots = vec![EMPTY; 1 << bits].into_boxed_slice();
        let shift = 64 - bits;
        let mask = slots.len() - 1;
        for &(r, d) in &near {
            let mut i = slot(r, shift);
            while slots[i] != EMPTY {
                assert_ne!(slots[i] >> 4, r, "keys must be distinct");
                i = (i + 1) & mask;
            }
            slots[i] = r << 4 | u64::from(d);
        }
        NearTable {
            slots,
            shift,
            limit,
        }
    }

    pub fn limit(&self) -> u8 {
        self.limit
    }

    /// Number of entries held.
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|&&s| s != EMPTY).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn bytes(&self) -> usize {
        self.slots.len() * 8
    }

    /// The distance of the entry with `key` if it is at most [`NearTable::limit`].
    #[inline(always)]
    pub fn get(&self, key: u64) -> Option<u8> {
        let r = key;
        let mask = self.slots.len() - 1;
        let mut i = slot(r, self.shift);
        loop {
            let s = self.slots[i];
            if s == EMPTY {
                return None;
            }
            if s >> 4 == r {
                return Some((s & 15) as u8);
            }
            i = (i + 1) & mask;
        }
    }
}

#[inline(always)]
fn slot(key: u64, shift: u32) -> usize {
    (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> shift) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coord::{C3Orientation, Coordinate, K4Orientation, stabilizing_moves};
    use crate::table::{BuildOptions, build};

    #[test]
    fn holds_exactly_the_near_entries() {
        let h1 = stabilizing_moves(&K4Orientation);
        let t = build(
            &C3Orientation,
            &h1,
            Encoding::Nibble,
            BuildOptions::default(),
        );
        let near = NearTable::new(&t, 5, |r| r * 7 + 3);
        let mut count = 0;
        for i in 0..C3Orientation.size() {
            let d = t.get(i);
            assert_eq!(near.get(i * 7 + 3), (d <= 5).then_some(d));
            count += usize::from(d <= 5);
        }
        assert_eq!(near.len(), count);
        assert_eq!(count as u64, t.layers()[..=5].iter().sum::<u64>());
    }
}
