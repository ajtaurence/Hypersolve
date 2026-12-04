//! The phase-1 table: distance to H1 over the K4 coordinate (2^30 entries).

use hypersolve_core::Move;
use hypersolve_tables::coord::K4Orientation;
use hypersolve_tables::file::fingerprint;
use hypersolve_tables::table::{BuildOptions, DepthTable, Encoding, build};

#[test]
#[ignore = "builds a 256 MB table; run with --release -- --ignored --nocapture"]
fn k4_distance_to_h1_matches_research() {
    let moves: Vec<Move> = Move::all().collect();
    let start = std::time::Instant::now();
    let progress = |d: u8, n: u64| eprintln!("  depth {d}: {n} ({:.1?})", start.elapsed());
    let t = build(
        &K4Orientation,
        &moves,
        Encoding::Mod3,
        BuildOptions {
            progress: Some(&progress),
            ..BuildOptions::default()
        },
    );
    eprintln!("built in {:.1?}, {} MB", start.elapsed(), t.bytes() >> 20);
    assert_eq!(
        t.layers(),
        [
            1,
            6,
            159,
            8_114,
            392_430,
            18_449_652,
            503_025_048,
            551_865_956,
            458
        ]
    );

    // Round trip through a file: write, then map with and without checksum verification.
    let dir = std::env::temp_dir().join(format!("hstab-k4-{}", std::process::id()));
    let path = dir.join("k4.hstab");
    let fp = fingerprint(&K4Orientation, &moves);
    let start = std::time::Instant::now();
    t.save(&path, "k4", fp).unwrap();
    eprintln!("saved in {:.1?}", start.elapsed());
    for verify in [false, true] {
        let start = std::time::Instant::now();
        let u = DepthTable::load(&path, "k4", fp, verify).unwrap();
        eprintln!("mapped (verify = {verify}) in {:.1?}", start.elapsed());
        assert_eq!(u.layers(), t.layers());
        assert!(u.words() == t.words());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
