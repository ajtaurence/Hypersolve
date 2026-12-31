//! The table file format.
//!
//! A file is a 4096-byte header followed by the payload, so the payload is page
//! aligned and can be memory-mapped and used in place. Header layout (little-endian):
//!
//! | offset | field |
//! |---|---|
//! | 0 | magic `HSTABLE\0` |
//! | 8 | format version (u32) |
//! | 12 | kind (u32) |
//! | 16 | name, 64 bytes, zero padded |
//! | 80 | fingerprint (u64): move set and coordinate behavior |
//! | 88 | 32 kind-specific parameters (u64 each) |
//! | 344 | payload length (u64) |
//! | 352 | payload xxh3 (u64) |
//! | 360 | header xxh3 of bytes 0..360 (u64) |
//!
//! Files are written to a temporary name and renamed, so a crash never leaves a
//! truncated file under the final name.

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hypersolve_core::{Cube, Move};
use xxhash_rust::xxh3::xxh3_64;

use crate::coord::Coordinate;

pub const MAGIC: [u8; 8] = *b"HSTABLE\0";
pub const FORMAT_VERSION: u32 = 2;
pub const HEADER_LEN: usize = 4096;
pub const N_PARAMS: usize = 32;
const NAME_LEN: usize = 64;
const HASHED_LEN: usize = 360;

/// What a file holds. (2 and 4 were kinds that no longer exist.)
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    DepthTable = 1,
    DescentTable = 3,
    ClassBall = 5,
    H1Ball = 7,
    CellFilter = 8,
}

/// A parsed header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub name: String,
    pub fingerprint: u64,
    pub params: [u64; N_PARAMS],
    pub payload_len: u64,
    pub payload_hash: u64,
}

impl Header {
    /// Checks that the file is the table `name` of this kind, built from the same
    /// definitions.
    pub fn check(&self, kind: Kind, name: &str, fingerprint: u64) -> Result<(), FileError> {
        let why = if self.kind != kind {
            format!("a {:?}, not a {kind:?}", self.kind)
        } else if self.name != name {
            format!("built for `{}`, not `{name}`", self.name)
        } else if self.fingerprint != fingerprint {
            "built from different definitions".to_owned()
        } else {
            return Ok(());
        };
        Err(FileError::Mismatch(why))
    }
}

/// Why a file could not be used.
#[derive(Debug)]
pub enum FileError {
    Io(io::Error),
    BadMagic,
    UnsupportedVersion(u32),
    CorruptHeader,
    Truncated,
    CorruptPayload,
    /// The file is intact but was built for something else (stale or wrong file).
    Mismatch(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::Io(e) => write!(f, "{e}"),
            FileError::BadMagic => write!(f, "not a Hypersolve table file"),
            FileError::UnsupportedVersion(v) => write!(f, "unsupported format version {v}"),
            FileError::CorruptHeader => write!(f, "header checksum mismatch"),
            FileError::Truncated => write!(f, "file is truncated"),
            FileError::CorruptPayload => write!(f, "payload checksum mismatch"),
            FileError::Mismatch(why) => write!(f, "table does not match: {why}"),
        }
    }
}

impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FileError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for FileError {
    fn from(e: io::Error) -> Self {
        FileError::Io(e)
    }
}

/// A fingerprint of the generator definitions in `moves` and of how `coord` ranks a
/// fixed set of states, so tables built from older definitions are rejected.
pub fn fingerprint<C: Coordinate + ?Sized>(coord: &C, moves: &[Move]) -> u64 {
    let mut data = Vec::new();
    data.extend_from_slice(&(moves.len() as u64).to_le_bytes());
    for m in moves {
        data.push(m.index() as u8);
        data.extend_from_slice(&m.cube().bytes());
    }
    data.extend_from_slice(&coord.size().to_le_bytes());
    let mut c = Cube::SOLVED;
    for (i, m) in Move::all().cycle().step_by(11).take(64).enumerate() {
        c = c.apply(m);
        if i % 4 == 0 {
            c = c.inverse();
        }
        data.extend_from_slice(&coord.rank(&c).to_le_bytes());
    }
    xxh3_64(&data)
}

fn encode_header(h: &Header) -> Vec<u8> {
    let mut b = vec![0u8; HEADER_LEN];
    b[0..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    b[12..16].copy_from_slice(&(h.kind as u32).to_le_bytes());
    let name = h.name.as_bytes();
    assert!(name.len() <= NAME_LEN, "table name too long");
    b[16..16 + name.len()].copy_from_slice(name);
    b[80..88].copy_from_slice(&h.fingerprint.to_le_bytes());
    for (i, p) in h.params.iter().enumerate() {
        b[88 + 8 * i..96 + 8 * i].copy_from_slice(&p.to_le_bytes());
    }
    b[344..352].copy_from_slice(&h.payload_len.to_le_bytes());
    b[352..360].copy_from_slice(&h.payload_hash.to_le_bytes());
    let hash = xxh3_64(&b[..HASHED_LEN]);
    b[360..368].copy_from_slice(&hash.to_le_bytes());
    b
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

fn decode_header(b: &[u8]) -> Result<Header, FileError> {
    if b.len() < HEADER_LEN {
        return Err(FileError::Truncated);
    }
    if b[0..8] != MAGIC {
        return Err(FileError::BadMagic);
    }
    let version = u32::from_le_bytes(b[8..12].try_into().unwrap());
    if version != FORMAT_VERSION {
        return Err(FileError::UnsupportedVersion(version));
    }
    if xxh3_64(&b[..HASHED_LEN]) != u64_at(b, 360) {
        return Err(FileError::CorruptHeader);
    }
    let kind = match u32::from_le_bytes(b[12..16].try_into().unwrap()) {
        1 => Kind::DepthTable,
        3 => Kind::DescentTable,
        5 => Kind::ClassBall,
        7 => Kind::H1Ball,
        8 => Kind::CellFilter,
        _ => return Err(FileError::CorruptHeader),
    };
    let name_bytes = &b[16..16 + NAME_LEN];
    let end = name_bytes.iter().position(|&x| x == 0).unwrap_or(NAME_LEN);
    let name =
        String::from_utf8(name_bytes[..end].to_vec()).map_err(|_| FileError::CorruptHeader)?;
    Ok(Header {
        kind,
        name,
        fingerprint: u64_at(b, 80),
        params: std::array::from_fn(|i| u64_at(b, 88 + 8 * i)),
        payload_len: u64_at(b, 344),
        payload_hash: u64_at(b, 352),
    })
}

/// Writes a file atomically. `header.payload_len` and `payload_hash` are filled in.
pub fn write(path: &Path, mut header: Header, payload: &[&[u8]]) -> io::Result<()> {
    header.payload_len = payload.iter().map(|p| p.len() as u64).sum();
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    for p in payload {
        hasher.update(p);
    }
    header.payload_hash = hasher.digest();

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A name no other writer on this machine has.
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
    let file = File::create_new(&tmp)?;
    let written = (|| {
        let mut w = BufWriter::with_capacity(1 << 20, file);
        w.write_all(&encode_header(&header))?;
        for p in payload {
            w.write_all(p)?;
        }
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        // It may be most of what filled the disk.
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Removes the temporary table files in `dir`, which interrupted writers have left.
pub(crate) fn remove_temporary(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        // As `write` names them: `tmp`, the process, `-`, a count.
        let temporary = path
            .extension()
            .and_then(|e| e.to_str()?.strip_prefix("tmp")?.split_once('-'))
            .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok());
        // The folder may hold other things too.
        if temporary && is_table(&path) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Whether a file begins like a table, as far as it goes.
fn is_table(path: &Path) -> bool {
    let mut start = Vec::new();
    let read = File::open(path).and_then(|f| f.take(8).read_to_end(&mut start));
    read.is_ok() && MAGIC.starts_with(&start)
}

/// A memory-mapped file with a validated header.
#[derive(Debug, Clone)]
pub struct Mapped {
    pub header: Header,
    pub map: Arc<memmap2::Mmap>,
}

impl Mapped {
    pub fn payload(&self) -> &[u8] {
        &self.map[HEADER_LEN..HEADER_LEN + self.header.payload_len as usize]
    }
}

/// Opens and validates a file. With `verify`, the payload checksum is checked too
/// (about 10 GB/s).
pub fn open(path: &Path, verify: bool) -> Result<Mapped, FileError> {
    let file = File::open(path)?;
    // SAFETY: the mapping is read-only. Like any memory-mapped file, its contents
    // could change if another process modifies the file; table files are only ever
    // replaced by rename, never modified in place.
    let map = unsafe { memmap2::Mmap::map(&file)? };
    let header = decode_header(&map)?;
    if (map.len() as u64) < HEADER_LEN as u64 + header.payload_len {
        return Err(FileError::Truncated);
    }
    let mapped = Mapped {
        header,
        map: Arc::new(map),
    };
    if verify && xxh3_64(mapped.payload()) != mapped.header.payload_hash {
        return Err(FileError::CorruptPayload);
    }
    Ok(mapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header {
            kind: Kind::DepthTable,
            name: "test".into(),
            fingerprint: 42,
            params: std::array::from_fn(|i| i as u64 * 3),
            payload_len: 0,
            payload_hash: 0,
        }
    }

    #[test]
    fn round_trip_and_corruption() {
        let dir = std::env::temp_dir().join(format!("hstab-file-test-{}", std::process::id()));
        let path = dir.join("t.hstab");
        let payload: Vec<u8> = (0..10_000u32).map(|i| (i * 7) as u8).collect();
        write(&path, header(), &[&payload[..5000], &payload[5000..]]).unwrap();

        let m = open(&path, true).unwrap();
        assert_eq!(m.payload(), &payload[..]);
        assert_eq!(m.header.params, header().params);
        assert_eq!(m.header.name, "test");

        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEADER_LEN + 17] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(open(&path, true), Err(FileError::CorruptPayload)));
        assert!(open(&path, false).is_ok());

        bytes[20] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(open(&path, false), Err(FileError::CorruptHeader)));

        std::fs::write(&path, &bytes[..HEADER_LEN + 10]).unwrap();
        assert!(matches!(
            open(&path, false),
            Err(FileError::CorruptHeader | FileError::Truncated)
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
