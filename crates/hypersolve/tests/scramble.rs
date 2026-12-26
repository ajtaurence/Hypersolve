//! Scramble seeds keep meaning the same states (no tables needed).

use hypersolve::scramble::{self, Seed};
use hypersolve_core::moves::to_moves;
use hypersolve_core::{Cube, Move, Notation, SignedPerm};

/// `(seed, index, moves)` for each fixture line.
fn fixtures() -> Vec<(Seed, u128, Vec<Move>)> {
    include_str!("fixtures/scrambles.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let mut words = l.splitn(3, ' ');
            let seed: Seed = words.next().unwrap().parse().unwrap();
            let index = words.next().unwrap().parse().unwrap();
            let twists = Notation::Standard
                .parse_sequence(words.next().unwrap())
                .unwrap();
            let (moves, frame) = to_moves(twists);
            assert_eq!(
                frame,
                SignedPerm::IDENTITY,
                "fixture moves have no rotations"
            );
            (seed, index, moves)
        })
        .collect()
}

#[test]
fn fixture_seeds_give_the_same_states() {
    let f = fixtures();
    assert_eq!(f.len(), 5);
    for (seed, index, moves) in f {
        assert_eq!(scramble::target(&seed.0).index(), index, "seed {seed}");
        assert_eq!(Cube::from_index(index), Some(scramble::target(&seed.0)));
        assert!(scramble::verify(&seed.0, &moves), "seed {seed}");
        // Any other seed, or any change to the moves, fails.
        assert!(!scramble::verify(&[seed.0.as_ref(), &[0]].concat(), &moves));
        assert!(!scramble::verify(&seed.0, &moves[1..]));
        let mut longer = moves.clone();
        longer.push(moves[0]);
        assert!(!scramble::verify(&seed.0, &longer));
    }
}
