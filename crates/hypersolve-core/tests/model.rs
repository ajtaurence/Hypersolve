//! Cross-checks of the fast model against the reference oracle, and known counts.

mod common;

use common::oracle::Oracle;
use hypersolve_core::Puzzle;
use hypersolve_core::geometry::{Face, SignedPerm};
use hypersolve_core::moves::{self, MOVE_FACES};
use hypersolve_core::{Cube, Move, N_MOVES, Twist};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

fn rng() -> StdRng {
    StdRng::seed_from_u64(0x2_4_2_4)
}

fn random_twist(rng: &mut StdRng) -> Twist {
    let face = Face::ALL[rng.random_range(0..8)];
    let twist = Twist::all(face).nth(rng.random_range(0..23)).unwrap();
    [twist, twist.across(), twist.whole()][rng.random_range(0..3)]
}

#[test]
fn generators() {
    assert_eq!(Move::all().len(), N_MOVES);
    let mut seen = std::collections::HashSet::new();
    for m in Move::all() {
        assert!(MOVE_FACES.contains(&m.face()));
        let after = Oracle::SOLVED.after(&[m.twist()]);
        assert_eq!(Oracle::of(&(*m.cube()).into()), after);
        m.cube().validate().unwrap();
        assert!(seen.insert(*m.cube()), "{m:?} duplicates another move");
        assert_eq!(m.cube().apply(m.inverse()), Cube::SOLVED);
        let mut c = Cube::SOLVED;
        for k in 1..=m.order() {
            c = c.apply(m);
            assert_eq!(c.is_solved(), k == m.order());
        }
    }
}

#[test]
fn states_match_the_oracle() {
    let mut rng = rng();
    for _ in 0..200 {
        let mut oracle = Oracle::SOLVED;
        let mut cube = Cube::SOLVED;
        for _ in 0..30 {
            let m = Move::new(rng.random_range(0..N_MOVES as u8)).unwrap();
            oracle.twist(m.twist());
            cube = cube.apply(m);
            cube.validate().unwrap();
        }
        assert_eq!(Oracle::of(&cube.into()), oracle);
        assert!(cube.then(&cube.inverse()).is_solved());
        assert!(cube.inverse().then(&cube).is_solved());
    }
}

/// Twists of any cell or the whole puzzle, one after another, and seen through symmetries.
#[test]
fn puzzles_match_the_oracle() {
    let mut rng = rng();
    let mut twists = |n| -> Vec<Twist> { (0..n).map(|_| random_twist(&mut rng)).collect() };
    for i in 0..100 {
        let (a, b) = (twists(15), twists(9));
        let (x, y) = (Puzzle::SOLVED.after(&a), Puzzle::SOLVED.after(&b));
        assert_eq!(Oracle::of(&x), Oracle::SOLVED.after(&a));
        assert_eq!(x.then(&y), x.after(&b));
        let back: Vec<Twist> = a.iter().rev().map(|t| t.inverse()).collect();
        assert_eq!(x.after(&back), Puzzle::SOLVED);
        for &s in SignedPerm::all().iter().skip(i % 7).step_by(7) {
            let seen: Vec<Twist> = a.iter().map(|t| t.conjugated(s)).collect();
            assert_eq!(x.conjugate(s), Puzzle::SOLVED.after(&seen), "{s:?}");
            assert_eq!(Oracle::of(&x.conjugate(s)), Oracle::of(&x).conjugate(s));
            if s.is_rotation() {
                let held = Oracle::of(&x).0.map(|g| s.compose(g));
                assert_eq!(Oracle::of(&x.rotated(s)), Oracle(held));
            }
        }
    }
}

#[test]
fn composition_is_associative_and_matches_sequences() {
    let mut rng = rng();
    let random_moves = |rng: &mut StdRng| -> Vec<Move> {
        (0..20)
            .map(|_| Move::new(rng.random_range(0..92)).unwrap())
            .collect()
    };
    for _ in 0..100 {
        let (a, b, c) = (
            random_moves(&mut rng),
            random_moves(&mut rng),
            random_moves(&mut rng),
        );
        let ca = Cube::SOLVED.apply_all(a.iter().copied());
        let cb = Cube::SOLVED.apply_all(b.iter().copied());
        let cc = Cube::SOLVED.apply_all(c.iter().copied());
        assert_eq!(ca.then(&cb), ca.apply_all(b.iter().copied()));
        assert_eq!(ca.then(&cb).then(&cc), ca.then(&cb.then(&cc)));
    }
}

#[test]
fn physical_twists_reduce_to_generators() {
    let mut rng = rng();
    for _ in 0..300 {
        let twists: Vec<Twist> = (0..25).map(|_| random_twist(&mut rng)).collect();
        let puzzle = Puzzle::SOLVED.after(&twists);
        assert_eq!(Oracle::of(&puzzle), Oracle::SOLVED.after(&twists));
        let (moves, frame) = moves::to_moves(twists.iter().copied());
        assert_eq!(Cube::SOLVED.apply_all(moves.iter().copied()), puzzle.cube());
        assert_eq!(puzzle.frame(), frame);

        // The final rotation can be written with at most two whole-puzzle twists.
        let rot = moves::rotation_twists(frame);
        assert!(rot.len() <= 2, "{} twists for {frame:?}", rot.len());
        assert_eq!(Puzzle::SOLVED.after(&rot), Puzzle::SOLVED.rotated(frame));

        let simplified = moves::simplify(&moves);
        assert_eq!(
            Cube::SOLVED.apply_all(simplified.iter().copied()),
            Cube::SOLVED.apply_all(moves.iter().copied())
        );
        assert!(simplified.windows(2).all(|w| w[0].face() != w[1].face()));
    }
}

#[test]
fn every_rotation_has_short_spelling() {
    for &r in SignedPerm::rotations() {
        assert!(moves::rotation_twists(r).len() <= 2);
    }
}

#[test]
fn random_states() {
    let mut rng = rng();
    for _ in 0..1000 {
        let c = Cube::random(&mut rng);
        c.validate().unwrap();
        assert_eq!(Cube::from_index(c.index()), Some(c));
        assert_eq!(c.to_string().parse::<Cube>(), Ok(c));
    }
}

fn sphere_sizes(max_depth: usize) -> Vec<usize> {
    common::sphere_layers(max_depth)
        .iter()
        .map(Vec::len)
        .collect()
}

/// Exact sphere sizes from the God's-number research project.
#[test]
fn sphere_sizes_to_depth_3() {
    assert_eq!(sphere_sizes(3), [1, 92, 6_150, 381_216]);
}

#[test]
#[ignore = "takes ~1 GB and tens of seconds; run with --release -- --ignored"]
fn sphere_size_depth_4() {
    assert_eq!(sphere_sizes(4)[4], 23_379_007);
}
