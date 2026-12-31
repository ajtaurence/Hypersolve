use super::exact::MOST_WAYS;
use super::*;
use crate::deepen::Found;
use crate::fast::{FastOptions, FastSolver};
use crate::optimal::{OptimalOptions, OptimalResult, OptimalSolver, OptimalTables};
use crate::stop::{Halt, Stop};
use hypersolve_core::stickers::Painting;
use hypersolve_core::{Face, N_MOVES};
use hypersolve_tables::cell_filter::CellFilter;
use hypersolve_tables::class_ball::ClassBall;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::HashMap;
use std::time::Duration;

fn scramble(rng: &mut StdRng, c: Cube, n: usize) -> Cube {
    c.apply_all((0..n).map(|_| Move::new(rng.random_range(0..92)).unwrap()))
}

/// For a search that `stop` ends, or the time.
fn until(stop: &Stop, time_limit: Option<Duration>) -> FastOptions {
    FastOptions {
        threads: 8,
        time_limit,
        stop: Some(stop.clone()),
        ..FastOptions::default()
    }
}

/// Some of the stickers of `cube`, held some way: by themselves, whole pieces or whole
/// colors.
fn goal(rng: &mut StdRng, cube: &Cube, kind: usize, keep: f64) -> Goal {
    let mut o = Oracle::from_cube(cube);
    o.rotate(SignedPerm::rotations()[rng.random_range(0..192)]);
    let colors = o.stickers();
    let pieces: [bool; 16] = std::array::from_fn(|_| rng.random_bool(keep));
    let faces: [bool; 8] = std::array::from_fn(|_| rng.random_bool(keep));
    let painting: Painting = std::array::from_fn(|i| {
        let on = match kind {
            0 => rng.random_bool(keep),
            1 => pieces[i / 4],
            _ => faces[colors[i] as usize],
        };
        on.then_some(colors[i])
    });
    Goal::painted(&painting)
}

fn end(cube: &Cube, path: &[Move]) -> Cube {
    cube.apply_all(path.iter().copied())
}

/// Those of `states` that look like the goal.
fn looks_right(goal: &Goal, states: &[Cube]) -> HashSet<Cube> {
    std::thread::scope(|s| {
        let right = |c: &&Cube| goal.is_met(&Oracle::from_cube(c));
        let parts: Vec<_> = states
            .chunks(states.len().div_ceil(16))
            .map(|part| s.spawn(move || part.iter().filter(right).copied().collect()))
            .collect();
        let parts = parts.into_iter().map(|p| p.join().unwrap());
        parts.flat_map(|p: Vec<Cube>| p).collect()
    })
}

/// Finds exactly the closest states that look like the goal, going through every state
/// around.
#[test]
fn finds_the_closest_states() {
    let mut rng = StdRng::seed_from_u64(1);
    let mut seen = [0; 4];
    let mut with_keys = 0;
    for i in 0..36 {
        let start = Cube::random(&mut rng);
        let keep = rng.random_range(0.1..0.8);
        // Three moves away takes a while to go through.
        let near = scramble(&mut rng, start, if i % 12 == 11 { 3 } else { i % 3 });
        let goal = goal(&mut rng, &near, i / 3 % 3, keep);
        let mut layer = vec![start];
        let mut all = HashSet::from([start]);
        let mut d = 0;
        let expected = loop {
            let right = looks_right(&goal, &layer);
            if !right.is_empty() {
                break right;
            }
            d += 1;
            layer = layer
                .iter()
                .flat_map(|c| Move::all().map(|m| c.apply(m)))
                .filter(|c| all.insert(*c))
                .collect();
        };
        seen[d] += 1;
        let solver = GoalSolver::new(&start, &goal, 8).unwrap();
        with_keys += u32::from(solver.near.is_some());
        let r = solver.solve(&OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(d),
            ..OptimalOptions::default()
        });
        assert!(r.finished);
        assert_eq!(r.lower_bound, d);
        let ends: HashSet<Cube> = r.solutions.iter().map(|p| end(&start, p)).collect();
        assert_eq!(ends, expected, "distance {d}");
        // The other search is only sure to end up somewhere right.
        let stop = Stop::new();
        let mut last = usize::MAX;
        solver.improve(None, &until(&stop, None), &mut |p| {
            assert!(p.len() < last && p.len() >= d);
            let end = Oracle::from_cube(&end(&start, p));
            assert!(goal.is_met(&end));
            last = p.len();
            stop.stop();
        });
        assert_ne!(last, usize::MAX);
    }
    assert!(seen.iter().all(|&n| n >= 2), "{seen:?}");
    assert!((8..30).contains(&with_keys), "{with_keys}");
}

/// Longer sequences than the shortest are listed too, unless they get there earlier.
#[test]
fn lists_what_does_not_get_there_earlier() {
    let mut products: HashMap<Cube, u32> = HashMap::new();
    for a in Move::all() {
        *products.entry(*a.cube()).or_default() += 1;
        for b in Move::all() {
            *products.entry(a.cube().apply(b)).or_default() += 1;
        }
    }
    // Two sets of colors that fit held several ways, and a few at random.
    let mut rng = StdRng::seed_from_u64(3);
    let mut goals = vec![[u8::MAX; 64]; 5];
    let set = |f: &[Face]| f.iter().fold(0, |c, &f| c | 1 << f as u8);
    goals[0][60] = set(&[Face::L, Face::D]);
    goals[0][4] = set(&[Face::R, Face::U, Face::O]);
    goals[0][1] = set(&[Face::L, Face::R, Face::U]);
    goals[0][2] = set(&[Face::B, Face::R, Face::L]);
    for goal in &mut goals[1..4] {
        for _ in 0..5 {
            goal[rng.random_range(0..64)] = rng.random_range(1..255);
        }
    }
    // One cell's pieces, which look right already.
    let solved = Oracle::SOLVED.stickers();
    for (i, colors) in goals[1].iter_mut().enumerate() {
        *colors = if i < 32 {
            1 << solved[i] as u8
        } else {
            u8::MAX
        };
    }
    let mut earlier = 0;
    let mut any_does = false;
    for goal in goals.into_iter().map(Goal::new) {
        let start = Cube::SOLVED;
        let Some(solver) = GoalSolver::new(&start, &goal, 8) else {
            continue;
        };
        let got = solver.solve(&OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(2),
            ..OptimalOptions::default()
        });
        assert!(got.finished);
        let met = |path: &[Move]| goal.is_met(&Oracle::from_cube(&end(&start, path)));
        let first: Vec<bool> = Move::all().map(|a| met(&[a])).collect();
        let mut expected = HashSet::new();
        if met(&[]) {
            expected.insert(Vec::new());
            assert_eq!(got.solutions[0], []);
        }
        if first.iter().all(|&x| x) {
            assert_eq!(got.solutions.len(), 1 + N_MOVES);
            any_does = true;
            continue;
        }
        for a in Move::all() {
            let one = first[a.index()];
            if one {
                expected.insert(vec![a]);
            }
            for b in Move::all().filter(|&b| met(&[a, b])) {
                if one {
                    earlier += 1;
                } else {
                    expected.insert(vec![a, b]);
                }
            }
        }
        // Of sequences that do the same only one is listed.
        let alone = |p: &&Vec<Move>| products[&end(&Cube::SOLVED, p)] == 1;
        let got: HashSet<Vec<Move>> = got.solutions.into_iter().collect();
        assert!(got.is_subset(&expected));
        assert!(expected.iter().filter(alone).all(|p| got.contains(p)));
    }
    assert!(earlier > 0 && any_does);
}

/// From a goal to another: the same as going through every sequence, and as what is found
/// from each state if one of them is.
#[test]
fn finds_the_closest_between_goals() {
    let mut rng = StdRng::seed_from_u64(5);
    let mut seen = [0; 3];
    let mut open = 0;
    for i in 0..24 {
        let state = Cube::random(&mut rng);
        let near = scramble(&mut rng, state, i % 3);
        let keep = rng.random_range(0.2..0.9);
        let from = if i % 4 == 0 {
            // All that the second is about, and more.
            goal(&mut rng, &state, 0, 0.95)
        } else {
            goal(&mut rng, &state, i / 3 % 3, keep)
        };
        let to = goal(&mut rng, &near, i / 9 % 3, keep);
        let towards = from.towards(&to);
        let leads = |path: &[Move]| {
            let mut moved = Oracle::SOLVED;
            for m in path {
                moved.twist(m.twist());
            }
            let found = towards.start(&moved);
            if let Some((start, r)) = found {
                assert!(from.shows(&start));
                let mut end = start;
                for m in path {
                    end.twist(m.twist());
                }
                end.rotate(r);
                assert!(to.shows(&end));
            }
            found.is_some()
        };
        let mut paths = vec![vec![]];
        let mut d = 0;
        let expected: Vec<Vec<Move>> = loop {
            let right: Vec<_> = paths.iter().filter(|p| leads(p)).cloned().collect();
            if !right.is_empty() {
                break right;
            }
            d += 1;
            let longer = paths.iter().flat_map(|p| {
                Move::all().map(move |m| p.iter().copied().chain([m]).collect::<Vec<_>>())
            });
            paths = longer.collect();
        };
        assert!(d <= i % 3, "the scramble does it");
        seen[d] += 1;
        let ends = |paths: &[Vec<Move>]| -> HashSet<Cube> {
            paths.iter().map(|p| end(&Cube::SOLVED, p)).collect()
        };
        let solver = GoalSolver::between(&from, &to, 8).unwrap();
        open += u32::from(matches!(solver.start, Start::Open(..)));
        let r = solver.solve(&OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(d),
            ..OptimalOptions::default()
        });
        assert!(r.finished);
        assert_eq!(r.lower_bound, d);
        assert_eq!(ends(&r.solutions), ends(&expected));
        let stop = Stop::new();
        let mut found = false;
        solver.improve(None, &until(&stop, None), &mut |p| {
            assert!(leads(p));
            found = true;
            stop.stop();
        });
        assert!(found);
    }
    assert!(seen.iter().all(|&n| n >= 2), "{seen:?}");
    assert!((8..22).contains(&open), "{open}");
}

/// Searching every way to fill in what is open finds what searching for the goal does.
#[test]
fn each_way_by_itself_finds_the_same() {
    let optimal = OptimalSolver::new(OptimalTables {
        ball: ClassBall::build(1, 8),
        cells: CellFilter::build(2, 1 << 20, 8),
    });
    let mut rng = StdRng::seed_from_u64(4);
    let (mut found, mut open) = (0, 0);
    for i in 0..12 {
        let a = Cube::random(&mut rng);
        let b = scramble(&mut rng, a, 3);
        let mut painted = |c: &Cube, open: usize| {
            let mut painting = Oracle::from_cube(c).stickers().map(Some);
            for p in rand::seq::index::sample(&mut rng, 16, open) {
                painting[4 * p..4 * p + 4].fill(None);
            }
            Goal::painted(&painting)
        };
        let solver = match i % 3 {
            0 => GoalSolver::new(&a, &painted(&b, 2), 8),
            1 => GoalSolver::between(&painted(&a, 2), &painted(&b, 0), 8),
            _ => GoalSolver::between(&painted(&a, 1), &painted(&b, 2), 8),
        };
        let solver = solver.unwrap();
        open += u32::from(matches!(solver.start, Start::Open(..)));
        let ways = solver.ways(MOST_WAYS).unwrap();
        let mut shorter = HashSet::new();
        for d in 1..=4 {
            let search = |each: bool| -> HashSet<Cube> {
                let mut ignore = |_: &[Move]| {};
                let found = Found::new(Halt::new(None, None, None), usize::MAX, &mut ignore);
                match each {
                    true => solver.each(&optimal, &ways, d, 8, &found),
                    false => solver.iteration(d, 8, &found),
                };
                let paths = found.into_list();
                assert!(paths.iter().all(|p| p.len() == d));
                paths.iter().map(|p| end(&Cube::SOLVED, p)).collect()
            };
            // Either may leave out longer ways to do the same.
            let new = |mut ends: HashSet<Cube>| {
                ends.retain(|e| !shorter.contains(e));
                ends
            };
            let ends = new(search(true));
            assert_eq!(ends, new(search(false)), "case {i}, length {d}");
            found += ends.len();
            shorter.extend(ends);
        }
    }
    assert!(found >= 12 && open >= 6, "{found}, {open}");
}

/// Farther away, the search with the table around the start agrees with the one
/// without.
#[test]
fn the_table_around_the_start_changes_nothing() {
    let mut rng = StdRng::seed_from_u64(2);
    let solved = Oracle::SOLVED.stickers();
    for (n, faces) in [
        (4, vec![]),
        (6, vec![]),
        (0, vec![Face::O]),
        (0, vec![Face::R]),
    ] {
        let painting =
            std::array::from_fn(|i| (i / 4 < n || faces.contains(&solved[i])).then_some(solved[i]));
        let c = Cube::random(&mut rng);
        let mut solver = GoalSolver::new(&c, &Goal::painted(&painting), 8).unwrap();
        let options = |length| OptimalOptions {
            max_solutions: usize::MAX,
            max_length: Some(length),
            ..OptimalOptions::default()
        };
        let d = solver.solve(&OptimalOptions::default()).lower_bound;
        assert!(d >= 4, "{d}");
        let with = solver.solve(&options(d));
        assert!(solver.near.take().is_some());
        let without = solver.solve(&options(d));
        let set = |r: &OptimalResult| r.solutions.iter().cloned().collect::<HashSet<_>>();
        assert_eq!(set(&with), set(&without));
        assert!(!with.solutions.is_empty());
    }
}

/// The same piece in two places.
#[test]
fn what_cannot_be_has_no_solver() {
    let solved = Oracle::SOLVED.stickers();
    let mut painting: Painting = [None; 64];
    for i in 0..4 {
        painting[i] = Some(solved[i]);
    }
    // The opposite position has its stickers on the same axes.
    for i in 0..4 {
        painting[4 * 15 + i] = Some(solved[i]);
    }
    let goal = Goal::painted(&painting);
    assert!(GoalSolver::new(&Cube::SOLVED, &goal, 4).is_none());
}

/// Far away, by filling in what is open.
#[test]
#[ignore = "needs the tables of the fast solver"]
fn fills_in_what_is_open() {
    let store = hypersolve_tables::store::TableStore::default();
    let fast = FastSolver::new(crate::FastTables::load(&store, Default::default()));
    let mut rng = StdRng::seed_from_u64(6);
    for (n, open) in [(12, false), (12, true), (15, false)] {
        let held = |rng: &mut StdRng, state: &Cube, n: usize| {
            let mut o = Oracle::from_cube(state);
            o.rotate(SignedPerm::rotations()[rng.random_range(0..192)]);
            let colors = o.stickers();
            Goal::painted(&std::array::from_fn(|i| (i / 4 < n).then_some(colors[i])))
        };
        let start = Cube::random(&mut rng);
        let to = held(&mut rng, &Cube::SOLVED, n);
        let from = held(&mut rng, &start, 13);
        let solver = match open {
            true => GoalSolver::between(&from, &to, 8),
            false => GoalSolver::new(&start, &to, 8),
        }
        .unwrap();
        assert_eq!(matches!(solver.start, Start::Open(..)), open);
        let towards = from.towards(&to);
        let stop = Stop::new();
        let mut last = usize::MAX;
        let limit = Some(Duration::from_secs(20));
        solver.improve(Some(&fast), &until(&stop, limit), &mut |p| {
            let mut moved = Oracle::SOLVED;
            for m in p {
                moved.twist(m.twist());
            }
            assert!(match open {
                true => towards.start(&moved).is_some(),
                false => to.is_met(&Oracle::from_cube(&end(&start, p))),
            });
            assert!(p.len() < last);
            last = p.len();
            if last <= 19 {
                stop.stop();
            }
        });
        assert!(last <= 19, "{last}");
    }
}

/// With everything painted, it is the usual problem.
#[test]
fn a_whole_painting_is_one_state() {
    let mut rng = StdRng::seed_from_u64(3);
    for n in 0..6 {
        let c = scramble(&mut rng, Cube::SOLVED, n);
        let goal = goal(&mut rng, &Cube::SOLVED, 0, 1.0);
        let solver = GoalSolver::new(&c, &goal, 8).unwrap();
        let r = solver.solve(&OptimalOptions::default());
        assert!(r.solutions[0].len() <= n);
        assert!(end(&c, &r.solutions[0]).is_solved());
    }
}
