//! Cross-checks of the fast model against the reference oracle, and known counts.

use hypersolve_core::geometry::{Face, SignedPerm};
use hypersolve_core::moves::{self, MOVE_FACES};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::twist::{Layer, cell_twists};
use hypersolve_core::{Cube, Move, N_MOVES, Twist};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

fn rng() -> StdRng {
    StdRng::seed_from_u64(0x2_4_2_4)
}

fn random_twist(rng: &mut StdRng) -> Twist {
    let face = Face::ALL[rng.random_range(0..8)];
    let rots = cell_twists(face);
    let rot = rots[rng.random_range(0..rots.len())].0;
    let layer = [Layer::This, Layer::Other, Layer::Both][rng.random_range(0..3)];
    Twist::new(face, rot, layer).unwrap()
}

#[test]
fn generators() {
    assert_eq!(Move::all().len(), N_MOVES);
    let mut seen = std::collections::HashSet::new();
    for m in Move::all() {
        assert!(MOVE_FACES.contains(&m.face()));
        let mut o = Oracle::SOLVED;
        o.twist(m.twist());
        assert_eq!(&o.to_cube(), m.cube());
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
fn fast_model_matches_oracle() {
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
        assert_eq!(oracle.to_cube(), cube);
        assert_eq!(Oracle::from_cube(&cube), oracle);
        assert!(cube.then(&cube.inverse()).is_solved());
        assert!(cube.inverse().then(&cube).is_solved());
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
        let mut oracle = Oracle::SOLVED;
        for &t in &twists {
            oracle.twist(t);
        }
        let (moves, frame) = moves::to_moves(twists.iter().copied());
        assert_eq!(
            Cube::SOLVED.apply_all(moves.iter().copied()),
            oracle.to_cube()
        );
        assert_eq!(oracle.pieces[15], frame);

        // The final rotation can be written with at most two whole-puzzle twists.
        let rot = moves::rotation_twists(frame);
        assert!(rot.len() <= 2, "{} twists for {frame:?}", rot.len());
        let mut r = Oracle::SOLVED;
        for t in rot {
            r.twist(t);
        }
        assert_eq!(r.pieces[0], frame);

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
        assert_eq!(Oracle::from_cube(&c).to_cube(), c);
    }
}

/// Number of states at each exact distance from solved, by breadth-first search.
fn sphere_sizes(max_depth: usize) -> Vec<usize> {
    let mut sizes = vec![1];
    let mut previous: Vec<u128> = vec![];
    let mut current: Vec<u128> = vec![Cube::SOLVED.to_u128()];
    for _ in 0..max_depth {
        let mut next: Vec<u128> = Vec::with_capacity(current.len() * N_MOVES);
        for &s in &current {
            let c = Cube::from_bytes(s.to_le_bytes()).unwrap();
            next.extend(Move::all().map(|m| c.apply(m).to_u128()));
        }
        next.sort_unstable();
        next.dedup();
        next.retain(|s| previous.binary_search(s).is_err() && current.binary_search(s).is_err());
        sizes.push(next.len());
        previous = std::mem::replace(&mut current, next);
    }
    sizes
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
