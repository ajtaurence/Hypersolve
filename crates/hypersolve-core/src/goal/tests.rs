use super::*;
use crate::moves::rotation_twists;
use crate::{A4, Cube, Move};
use rand::{Rng, SeedableRng};

/// Turning the whole puzzle keeps what twists can't change, which [`some_bytes`] goes by.
#[test]
fn rotations_are_even() {
    for &r in SignedPerm::rotations() {
        let bytes = Oracle::rotated(r).bytes();
        let turned: u32 = bytes
            .iter()
            .map(|b| u32::from(A4::new(b >> 4).unwrap().c3()))
            .sum();
        assert!(turned.is_multiple_of(3));
        let larger = |p: usize| {
            bytes[..p]
                .iter()
                .filter(|&b| b & 15 > bytes[p] & 15)
                .count()
        };
        assert_eq!((0..16).map(larger).sum::<usize>() % 2, 0);
    }
}

/// Finds a state among a few choices for each position exactly when there is one, though
/// the first ones tried leave an odd permutation.
#[test]
fn finds_a_state_if_there_is_one() {
    let all = 0xfff;
    let mut pieces: [Pieces; N_POSITIONS] =
        std::array::from_fn(|p| std::array::from_fn(|h| if h == p { all } else { 0 }));
    // Two swapped, and two that can be either way.
    (pieces[2], pieces[3]) = (pieces[3], pieces[2]);
    assert_eq!(some_state(&pieces), None);
    for p in [0, 1] {
        (pieces[p][0], pieces[p][1]) = (all, all);
    }
    let state = some_state(&pieces).expect("both swapped");
    assert!(state.to_cube().validate().is_ok());
    // One piece turned by a third can't be made up for.
    for (p, pieces) in pieces.iter_mut().enumerate() {
        let turned = |o: &u8| A4::new(*o).unwrap().c3() == u8::from(p == 5);
        let only = (0..12).filter(turned).fold(0, |s, o| s | 1 << o);
        for set in pieces {
            *set &= only;
        }
    }
    assert_eq!(some_state(&pieces), None);
    assert_eq!(in_some_state(&pieces), [NONE; N_POSITIONS]);

    let mut rng = rand::rngs::StdRng::seed_from_u64(4);
    for _ in 0..200 {
        // Around a state there always is one.
        let cube = Cube::random(&mut rng);
        let mut pieces = [NONE; N_POSITIONS];
        for (p, pieces) in pieces.iter_mut().enumerate() {
            let b = cube.bytes()[p];
            pieces[usize::from(b & 15)] = 1 << (b >> 4);
            for _ in 0..rng.random_range(0..4) {
                pieces[rng.random_range(0..16)] |= rng.random_range(0..1 << 12);
            }
        }
        let state = some_state(&pieces).expect("the one it is around");
        let kept = in_some_state(&pieces);
        for (p, h, o) in (0..16 * 16 * 12).map(|i| (i / 192, i / 12 % 16, i % 12)) {
            let mut one = pieces;
            one[p] = NONE;
            one[p][h] = pieces[p][h] & 1 << o;
            let fits = some_state(&one).is_some();
            assert_eq!(kept[p][h] >> o & 1 == 1, fits);
        }
        assert!(state.to_cube().validate().is_ok());
        for (p, b) in state.bytes().into_iter().enumerate() {
            assert_ne!(pieces[p][usize::from(b & 15)] >> (b >> 4) & 1, 0);
        }
    }
}

/// Fills in what is open, also when most ways to start lead nowhere: the first two
/// positions hold either of two pieces, but only one way around is an even permutation.
#[test]
fn fills_in_what_is_open() {
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    let solved = Oracle::SOLVED.stickers();
    let set = |f: &[Face]| f.iter().fold(0, |c, &f| c | 1 << f as u8);
    let mut colors: [Colors; N_STICKERS] = std::array::from_fn(|i| {
        let p = i / 4;
        set(&solved[4 * p..4 * p + 4])
    });
    let own = |p: usize| set(&solved[4 * p..4 * p + 4]);
    for p in 0..2 {
        // Their differing colors first and last, the common ones in between.
        let common = own(0) & own(1);
        let mut common = Face::ALL.iter().filter(|&&f| common >> f as u8 & 1 == 1);
        let ends = own(0) ^ own(1) | set(&[*common.next().unwrap()]);
        colors[4 * p] = ends;
        colors[4 * p + 1] = set(&[*common.next().unwrap()]);
        colors[4 * p + 2] = set(&[*common.next().unwrap()]);
        colors[4 * p + 3] = ends;
    }
    let fillings = Goal::new(colors).fillings();
    for _ in 0..50 {
        let state = fillings.random(&mut rng).expect("solved is one, turned");
        assert!(state.to_cube().validate().is_ok());
    }
    // Everything open: any state may come up.
    let any = Goal::new([ANY; N_STICKERS]).fillings();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..200 {
        let state = any.random(&mut rng).unwrap();
        assert!(state.to_cube().validate().is_ok());
        for (p, b) in state.bytes().into_iter().enumerate() {
            seen.insert((p, b));
        }
    }
    assert!(seen.len() > 1800, "{}", seen.len());
}

#[test]
fn counts_the_ways_to_fill_in() {
    let mut rng = rand::rngs::StdRng::seed_from_u64(6);
    // With `n` pieces unknown, half their arrangements with a third of their turns.
    let solved = Oracle::SOLVED.stickers();
    for (n, ways) in [(1, 4), (2, 48), (3, 1728)] {
        let colors = std::array::from_fn(|i| match i / 4 < n {
            true => ANY,
            false => 1 << solved[i] as u8,
        });
        let fillings = Goal::new(colors).fillings();
        let all = fillings.all(ways).unwrap();
        assert!(fillings.all(ways - 1).is_none());
        assert!(all.iter().all(|s| s.to_cube().validate().is_ok()));
        let all: std::collections::HashSet<_> = all.iter().map(Oracle::bytes).collect();
        assert_eq!(all.len(), ways);
        for _ in 0..100 {
            assert!(all.contains(&fillings.random(&mut rng).unwrap().bytes()));
        }
    }
    assert!(Goal::new([ANY; N_STICKERS]).fillings().all(5000).is_none());
}

/// Finding a start for what twists do agrees with twisting states that look right.
#[test]
fn towards_finds_every_start() {
    let mut rng = rand::rngs::StdRng::seed_from_u64(8);
    let mut goal = |keep: f64| {
        let colors = Oracle::from_cube(&Cube::random(&mut rng)).stickers();
        Goal::new(colors.map(|c| match rng.random_bool(keep) {
            true => 1 << c as u8,
            false => ANY,
        }))
    };
    let goals: Vec<(Goal, Goal)> = (0..60)
        .map(|i| [(0.2, 0.1), (0.4, 0.3), (0.7, 0.7)][i % 3])
        .map(|(a, b)| (goal(a), goal(b)))
        .collect();
    let mut rng = rand::rngs::StdRng::seed_from_u64(9);
    let (mut some, mut none) = (0, 0);
    for (from, to) in goals {
        let towards = from.towards(&to);
        let mut moved = Oracle::SOLVED;
        for _ in 0..rng.random_range(0..4) {
            moved.twist(Move::new(rng.random_range(0..92)).unwrap().twist());
        }
        let found = towards.start(&moved);
        // States of `from` that are moved, and all ways to hold each.
        let fillings = from.fillings();
        let mut least: Option<usize> = None;
        for _ in 0..300 {
            let end = fillings.random(&mut rng).unwrap().then(&moved);
            for r in to.rotations(&end) {
                let n = rotation_twists(r).len();
                least = Some(least.map_or(n, |l| l.min(n)));
            }
        }
        if let Some(n) = least {
            let (start, r) = found.expect("one was found by chance");
            assert!(from.shows(&start));
            let mut end = start.then(&moved);
            end.rotate(r);
            assert!(to.shows(&end));
            assert!(rotation_twists(r).len() <= n);
            some += 1;
        }
        none += usize::from(found.is_none());
    }
    assert!(some >= 5 && none >= 5, "{some} {none}");
}

/// The backward view agrees with looking at the stickers.
#[test]
fn backward_matches_are_what_shows() {
    let mut rng = rand::rngs::StdRng::seed_from_u64(1);
    let moves: Vec<Move> = Move::all().collect();
    let (mut met, mut keyed) = (0, 0);
    for n in 0..300 {
        let mut start = Oracle::from_cube(&Cube::random(&mut rng));
        start.rotate(SignedPerm::rotations()[rng.random_range(0..192)]);
        let path: Vec<Move> = (0..n % 4).map(|_| moves[rng.random_range(0..92)]).collect();
        // Some of the stickers of a state one move away or not at all.
        let mut target = start;
        for m in path.iter().skip(n % 2) {
            target.twist(m.twist());
        }
        let keep = rng.random_range(0.02..0.9);
        let colors = target.stickers();
        let goal = Goal::new(match n % 3 {
            // Now and then with other colors allowed too.
            0 => colors.map(|c| {
                let others = if rng.random_bool(0.1) {
                    rng.random()
                } else {
                    0
                };
                match rng.random_bool(keep) {
                    true => 1 << c as u8 | others,
                    false => ANY,
                }
            }),
            // Whole pieces.
            1 => {
                let pieces: [bool; 16] = std::array::from_fn(|_| rng.random_bool(keep));
                std::array::from_fn(|i| {
                    if pieces[i / 4] {
                        1 << colors[i] as u8
                    } else {
                        ANY
                    }
                })
            }
            // Some colors, or either of an axis.
            _ => {
                let wanted: u8 = rng.random();
                let axes: u8 = rng.random();
                colors.map(|c| {
                    let axis = c.axis().index();
                    let both = Face::ALL.into_iter().filter(|f| f.axis() == c.axis());
                    match (axes >> axis & 1 == 1, wanted >> c as u8 & 1 == 1) {
                        (true, _) => both.fold(0, |s, f| s | 1 << f as u8),
                        (_, true) => 1 << c as u8,
                        _ => ANY,
                    }
                })
            }
        });
        let filled = goal.random_state(&mut rng).expect("the target is one");
        assert!(goal.shows(&filled) && filled.to_cube().validate().is_ok());
        let stickers = filled.stickers();
        assert!((0..64).all(|i| goal.colors[i] >> stickers[i] as u8 & 1 == 1));
        let back = goal.backward(&start);
        let turn = goal.anchor_turn();
        let y = Cube::SOLVED.apply_all(path.iter().copied());
        let right = back.holds_after(&y);
        // The moves as twists of the puzzle as it is held, whichever way it met it.
        for (i, w) in back.holds.iter().enumerate() {
            let mut end = start;
            for m in &path {
                end.twist(m.twist().conjugated(w.inverse()));
            }
            let holds = right[i / 64] >> (i % 64) & 1 == 1;
            let mut held = end;
            held.rotate(turn.inverse().compose(*w));
            assert_eq!(goal.shows(&held), holds);
            met += usize::from(holds);
            if let Some(keys) = &back.keys {
                keyed += 1;
                // Part of the way there, the state is what the rest wants.
                let (first, rest) = path.split_at(path.len() / 2);
                let x = first.iter().fold(back.starts[i], |x, m| x.then(m.cube()));
                let y = Cube::SOLVED.apply_all(rest.iter().copied());
                assert_eq!(keys.of_state(&x) as u64 == keys.wanted_before(&y), holds);
            }
        }
    }
    assert!(met > 50 && keyed > 50, "{met} {keyed}");
}
