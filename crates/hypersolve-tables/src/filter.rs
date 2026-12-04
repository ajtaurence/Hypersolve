//! Binary fuse filters: compact, static approximate sets of 64-bit keys.
//!
//! A filter never misses a key it was built from, and reports a non-member as present
//! with probability about 2^-8 ([`Width::W8`], about 9 bits per key) or 2^-16
//! ([`Width::W16`], about 18). Over a ball of states around solved this gives
//! a sound lower bound: a miss proves the state lies outside the ball; a false positive
//! only weakens the bound (see [`crate::bound::BallBound`]).
//!
//! Keys must be distinct 64-bit hashes. Past roughly 10^10 keys, 64-bit hash collisions
//! between distinct states start to matter; a collision can only cause false positives.

use std::path::Path;
use std::sync::Arc;

use xorf::{
    BinaryFuse8, BinaryFuse8Ref, BinaryFuse16, BinaryFuse16Ref, DmaSerializable, Filter, FilterRef,
};

use crate::file::{FileError, Header, Kind, N_PARAMS, open, write};

/// Fingerprint width.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Width {
    W8,
    W16,
}

impl Width {
    fn id(self) -> u64 {
        match self {
            Width::W8 => 8,
            Width::W16 => 16,
        }
    }

    fn from_id(id: u64) -> Option<Width> {
        match id {
            8 => Some(Width::W8),
            16 => Some(Width::W16),
            _ => None,
        }
    }
}

/// Bytes reserved for the filter descriptor at the start of the payload, so the
/// fingerprints that follow stay aligned.
const DESCRIPTOR_SPACE: usize = 64;

enum Backing {
    Owned(#[allow(dead_code)] Box<[u8]>),
    Mapped(#[allow(dead_code)] Arc<memmap2::Mmap>),
}

enum Probe {
    W8(BinaryFuse8Ref<'static>),
    W16(BinaryFuse16Ref<'static>),
}

/// A binary fuse filter whose fingerprints live in memory it owns or in a mapped file.
pub struct FuseFilter {
    // Borrows from `backing`; declared first so it is dropped first.
    probe: Probe,
    descriptor: [u8; DESCRIPTOR_SPACE],
    fingerprints: &'static [u8],
    keys: u64,
    _backing: Backing,
}

impl std::fmt::Debug for FuseFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FuseFilter")
            .field("width", &self.width())
            .field("keys", &self.keys)
            .field("bytes", &self.fingerprints.len())
            .finish()
    }
}

impl FuseFilter {
    /// Builds a filter from keys (duplicates are removed first).
    pub fn build(mut keys: Vec<u64>, width: Width) -> FuseFilter {
        keys.sort_unstable();
        keys.dedup();
        let mut descriptor = [0u8; DESCRIPTOR_SPACE];
        let fingerprints: Box<[u8]> = match width {
            Width::W8 => {
                let f = BinaryFuse8::try_from(&keys)
                    .expect("binary fuse construction succeeds on distinct keys");
                f.dma_copy_descriptor_to(&mut descriptor[..BinaryFuse8::DESCRIPTOR_LEN]);
                f.dma_fingerprints().into()
            }
            Width::W16 => {
                let f = BinaryFuse16::try_from(&keys)
                    .expect("binary fuse construction succeeds on distinct keys");
                f.dma_copy_descriptor_to(&mut descriptor[..BinaryFuse16::DESCRIPTOR_LEN]);
                f.dma_fingerprints().into()
            }
        };
        // SAFETY: the boxed slice's heap allocation does not move when the box does,
        // and it is kept alive in `_backing` for as long as the returned filter exists.
        let fps: &'static [u8] =
            unsafe { std::slice::from_raw_parts(fingerprints.as_ptr(), fingerprints.len()) };
        FuseFilter::assemble(
            width,
            descriptor,
            fps,
            keys.len() as u64,
            Backing::Owned(fingerprints),
        )
    }

    fn assemble(
        width: Width,
        descriptor: [u8; DESCRIPTOR_SPACE],
        fingerprints: &'static [u8],
        keys: u64,
        backing: Backing,
    ) -> FuseFilter {
        let probe = match width {
            Width::W8 => Probe::W8(BinaryFuse8Ref::from_dma(&descriptor, fingerprints)),
            Width::W16 => Probe::W16(BinaryFuse16Ref::from_dma(&descriptor, fingerprints)),
        };
        FuseFilter {
            probe,
            descriptor,
            fingerprints,
            keys,
            _backing: backing,
        }
    }

    pub fn width(&self) -> Width {
        match self.probe {
            Probe::W8(_) => Width::W8,
            Probe::W16(_) => Width::W16,
        }
    }

    /// Number of distinct keys it was built from.
    pub fn keys(&self) -> u64 {
        self.keys
    }

    /// Bytes of fingerprints.
    pub fn bytes(&self) -> usize {
        self.fingerprints.len()
    }

    /// Whether `key` may be in the set. `false` is certain.
    #[inline]
    pub fn contains(&self, key: u64) -> bool {
        match &self.probe {
            Probe::W8(f) => f.contains(&key),
            Probe::W16(f) => f.contains(&key),
        }
    }

    /// Writes the filter. `params` are kind-specific values stored after the filter's
    /// own (at most `N_PARAMS - 2`).
    pub fn save(
        &self,
        path: &Path,
        name: &str,
        fingerprint: u64,
        params: &[u64],
    ) -> std::io::Result<()> {
        assert!(params.len() + 2 <= N_PARAMS, "too many parameters");
        let mut p = [0u64; N_PARAMS];
        p[0] = self.width().id();
        p[1] = self.keys;
        p[2..2 + params.len()].copy_from_slice(params);
        let header = Header {
            kind: Kind::FuseFilter,
            name: name.to_owned(),
            fingerprint,
            params: p,
            payload_len: 0,
            payload_hash: 0,
        };
        write(path, header, &[&self.descriptor, self.fingerprints])
    }

    /// Maps a filter file, checking it was built for `name` with `fingerprint`. Returns
    /// the filter and the extra parameters given to [`FuseFilter::save`].
    pub fn load(
        path: &Path,
        name: &str,
        fingerprint: u64,
        verify: bool,
    ) -> Result<(FuseFilter, [u64; N_PARAMS - 2]), FileError> {
        let m = open(path, verify)?;
        let h = &m.header;
        if h.kind != Kind::FuseFilter || h.name != name || h.fingerprint != fingerprint {
            return Err(FileError::Mismatch(format!(
                "`{}` is not filter `{name}` with this fingerprint",
                path.display()
            )));
        }
        let width = Width::from_id(h.params[0]).ok_or(FileError::CorruptHeader)?;
        if (h.payload_len as usize) < DESCRIPTOR_SPACE {
            return Err(FileError::CorruptHeader);
        }
        let payload = m.payload();
        let mut descriptor = [0u8; DESCRIPTOR_SPACE];
        descriptor.copy_from_slice(&payload[..DESCRIPTOR_SPACE]);
        let len = payload.len() - DESCRIPTOR_SPACE;
        let fps_ptr = payload[DESCRIPTOR_SPACE..].as_ptr();
        if width == Width::W16 && (!len.is_multiple_of(2) || !fps_ptr.cast::<u16>().is_aligned()) {
            return Err(FileError::CorruptHeader);
        }
        // SAFETY: the mapping is kept alive in `_backing` for the filter's lifetime and
        // is never modified in place (see `file::open`).
        let fingerprints: &'static [u8] = unsafe { std::slice::from_raw_parts(fps_ptr, len) };
        let extra = std::array::from_fn(|i| h.params[i + 2]);
        let keys = h.params[1];
        let filter = FuseFilter::assemble(
            width,
            descriptor,
            fingerprints,
            keys,
            Backing::Mapped(m.map.clone()),
        );
        Ok((filter, extra))
    }
}

/// A 64-bit key for a 128-bit value (a state's index or canonical bytes).
#[inline]
pub fn hash128(x: u128) -> u64 {
    xxhash_rust::xxh3::xxh3_64(&x.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn splitmix(mut x: u64) -> u64 {
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    #[test]
    fn no_false_negatives_and_expected_fp_rate() {
        let keys: Vec<u64> = (0..200_000).map(splitmix).collect();
        for (width, max_fp) in [(Width::W8, 0.006), (Width::W16, 0.0001)] {
            let f = FuseFilter::build(keys.clone(), width);
            assert!(keys.iter().all(|&k| f.contains(k)));
            let trials = 1_000_000u64;
            let fp = (0..trials)
                .filter(|&i| f.contains(splitmix((i + 1) << 40)))
                .count();
            assert!(
                (fp as f64 / trials as f64) < max_fp,
                "{width:?}: {fp} false positives"
            );
            let bits = f.bytes() as f64 * 8.0 / keys.len() as f64;
            assert!(
                bits < if width == Width::W8 { 9.5 } else { 19.0 },
                "{bits} bits per key"
            );
        }
    }

    #[test]
    fn save_and_map() {
        let dir = std::env::temp_dir().join(format!("hstab-filter-test-{}", std::process::id()));
        let keys: Vec<u64> = (0..50_000).map(splitmix).collect();
        for width in [Width::W8, Width::W16] {
            let f = FuseFilter::build(keys.clone(), width);
            let path = dir.join(format!("{width:?}.hstab"));
            f.save(&path, "ball", 7, &[3]).unwrap();
            let (g, extra) = FuseFilter::load(&path, "ball", 7, true).unwrap();
            assert_eq!(extra[0], 3);
            assert_eq!(g.width(), width);
            assert_eq!(g.keys(), keys.len() as u64);
            for i in 0..100_000 {
                assert_eq!(f.contains(splitmix(i)), g.contains(splitmix(i)));
            }
            assert!(matches!(
                FuseFilter::load(&path, "ball", 8, true),
                Err(FileError::Mismatch(_))
            ));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
