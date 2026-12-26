//! Bounds from both ends (needs about 1.3 GB of tables, built on first use into the
//! default table directory).

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use hypersolve::{BoundsOptions, BoundsSolver, FastOptions, OptimalOptions, Stop, scramble};
use hypersolve_core::{Cube, Move};
use hypersolve_tables::store::TableStore;
use hypersolve_tables::table::BuildOptions;
use rand::{Rng, SeedableRng};

fn solver() -> &'static BoundsSolver {
    static S: OnceLock<BoundsSolver> = OnceLock::new();
    S.get_or_init(|| BoundsSolver::load(&TableStore::default(), BuildOptions::default()).unwrap())
}

/// A progress event as (lower, witness).
type Event = (usize, Option<Vec<Move>>);

fn run(c: &Cube, options: &BoundsOptions) -> (hypersolve::BoundsResult, Vec<Event>) {
    let events = Mutex::new(Vec::new());
    let r = solver().solve_with(c, options, &mut |p| {
        assert_eq!(p.upper(), p.witness.map(<[Move]>::len));
        events
            .lock()
            .unwrap()
            .push((p.lower, p.witness.map(<[Move]>::to_vec)));
    });
    (r, events.into_inner().unwrap())
}

/// Every witness solves the state, lower bounds only rise, upper bounds only fall,
/// and the lower bound never passes the upper.
fn check_events(c: &Cube, events: &[Event]) {
    for w in events.windows(2) {
        assert!(w[0].0 <= w[1].0, "lower bound fell");
        if let (Some(a), Some(b)) = (&w[0].1, &w[1].1) {
            assert!(b.len() <= a.len(), "upper bound rose");
        }
    }
    for (lower, witness) in events {
        if let Some(w) = witness {
            assert!(c.apply_all(w.iter().copied()).is_solved());
            assert!(*lower <= w.len());
        }
    }
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn bounds_meet_on_short_scrambles() {
    let r = solver().solve(&Cube::SOLVED, &BoundsOptions::default());
    assert_eq!((r.lower, r.upper()), (0, Some(0)));
    let all: Vec<Move> = Move::all().collect();
    let mut rng = rand::rngs::StdRng::seed_from_u64(11);
    for n in 1..=9 {
        let c = (0..n).fold(Cube::SOLVED, |c, _| c.apply(all[rng.random_range(0..92)]));
        let (r, events) = run(&c, &BoundsOptions::default());
        check_events(&c, &events);
        assert!(
            r.is_optimal(),
            "scramble of {n}: {} .. {:?}",
            r.lower,
            r.upper()
        );
        let optimal = solver().optimal().solve(&c, &OptimalOptions::default());
        assert_eq!(r.lower, optimal.solutions[0].len());
        assert_eq!(events.last().map(|e| e.0), Some(r.lower));
    }
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn bounds_on_a_random_state_are_sound() {
    let mut rng = rand::rngs::StdRng::seed_from_u64(12);
    let c = Cube::random(&mut rng);
    let options = BoundsOptions {
        time_limit: Some(Duration::from_secs(2)),
        ..BoundsOptions::default()
    };
    let (r, events) = run(&c, &options);
    check_events(&c, &events);
    assert!(!r.is_optimal());
    assert!((8..=12).contains(&r.lower), "lower {}", r.lower);
    let upper = r.upper().unwrap();
    assert!((15..=24).contains(&upper), "upper {upper}");
    assert!(c.apply_all(r.solution.unwrap()).is_solved());
    assert!(r.elapsed < Duration::from_secs(4));
}

/// Runs `search` with a fresh [`Stop`] that is set after 300 ms; returns its result
/// and checks that it ended soon after.
fn stopped_after_300ms<T>(search: impl FnOnce(Stop) -> T) -> T {
    let stop = Stop::new();
    let start = Instant::now();
    let r = std::thread::scope(|s| {
        let handle = stop.clone();
        s.spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            handle.stop();
        });
        search(stop)
    });
    let t = start.elapsed();
    assert!(t < Duration::from_secs(3), "stopped after {t:?}");
    r
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn stop_ends_every_search_with_sound_results() {
    let solver = solver();
    let c = Cube::random(&mut rand::rngs::StdRng::seed_from_u64(5));

    let r = stopped_after_300ms(|stop| {
        solver.fast().solve(
            &c,
            &FastOptions {
                time_limit: None,
                stop: Some(stop),
                ..FastOptions::default()
            },
        )
    });
    let s = r.solution.expect("300 ms finds a solution");
    assert!(c.apply_all(s.iter().copied()).is_solved());

    let r = stopped_after_300ms(|stop| {
        solver.optimal().solve(
            &c,
            &OptimalOptions {
                stop: Some(stop),
                ..OptimalOptions::default()
            },
        )
    });
    assert!(!r.finished && r.solutions.is_empty());
    assert!((9..=20).contains(&r.lower_bound), "{}", r.lower_bound);

    let (r, events) = stopped_after_300ms(|stop| {
        run(
            &c,
            &BoundsOptions {
                time_limit: None,
                stop: Some(stop),
                ..BoundsOptions::default()
            },
        )
    });
    check_events(&c, &events);
    assert!(r.upper().is_some() && r.lower <= r.upper().unwrap());
}

#[test]
#[ignore = "loads or builds ~1.3 GB of tables; run with --release -- --ignored"]
fn scrambles_reach_their_seed() {
    let fast = solver().fast();
    let options = FastOptions {
        time_limit: Some(Duration::from_millis(100)),
        ..FastOptions::default()
    };
    let mut rng = rand::rngs::StdRng::seed_from_u64(9);
    for _ in 0..3 {
        let s = scramble::random(fast, &mut rng, &options).unwrap();
        assert_eq!(s.seed.0.len(), scramble::SEED_BYTES);
        assert!(scramble::verify(&s.seed.0, &s.moves));
        assert_eq!(s.state(), scramble::target(&s.seed.0));
        assert!(s.moves.len() <= 26);
        // The same seed gives the same state, whatever moves the solver finds.
        let again = scramble::from_seed(fast, s.seed.clone(), &options).unwrap();
        assert_eq!(again.state(), s.state());
        assert!(!scramble::verify(&s.seed.0, &s.moves[1..]));
    }
}
