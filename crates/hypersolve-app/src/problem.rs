//! The problem: get from one state to another. Each end is a start (solved, painted
//! or random) followed by twists. The state to get to may be left partly open, by a
//! painting with blanks.

use std::collections::HashMap;
use std::sync::Mutex;

use hypersolve::scramble::{self, SEED_BYTES, Seed};
use hypersolve_core::geometry::{position_index, position_vector};
use hypersolve_core::moves::rotation_twists;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{Deduction, N_STICKERS, Painting, deduce, sticker};
use hypersolve_core::{Cube, Goal, Move, Twist};
use serde::{Deserialize, Serialize};

use crate::panels::ends::End;

/// What an end's twists are applied to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Base {
    #[default]
    Solved,
    /// A real puzzle's colors, painted sticker by sticker.
    Painted,
    /// The random state of the end's seed.
    Random,
}

impl Base {
    pub const ALL: [Base; 3] = [Base::Solved, Base::Painted, Base::Random];

    pub fn name(self) -> &'static str {
        match self {
            Base::Solved => "Solved",
            Base::Painted => "Painted",
            Base::Random => "Random",
        }
    }
}

fn new_seed() -> Seed {
    Seed(Box::new(rand::random::<[u8; SEED_BYTES]>()))
}

/// One end of the problem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Endpoint {
    pub base: Base,
    /// Kept while another base is chosen, as is the seed.
    #[serde(with = "painting_text")]
    pub painting: Painting,
    /// Show forced colors while painting (the state always uses them).
    pub live_fill: bool,
    #[serde(with = "seed_text")]
    pub seed: Seed,
    #[serde(with = "twists_text")]
    pub twists: Vec<Twist>,
}

impl Default for Endpoint {
    fn default() -> Self {
        Endpoint {
            base: Base::Solved,
            painting: [None; N_STICKERS],
            live_fill: true,
            seed: new_seed(),
            twists: Vec::new(),
        }
    }
}

impl Endpoint {
    /// Draws a new random state.
    pub fn draw_seed(&mut self) {
        self.seed = new_seed();
    }

    /// Starts from what `other` does, keeping a painting or seed that isn't replaced.
    fn copy_start(&mut self, other: &Endpoint) {
        self.base = other.base;
        match other.base {
            Base::Solved => {}
            Base::Painted => {
                self.painting = other.painting;
                self.live_fill = other.live_fill;
            }
            Base::Random => self.seed.clone_from(&other.seed),
        }
    }

    /// The state before the twists.
    pub fn start(&self) -> Result<Oracle, String> {
        match self.base {
            Base::Solved => Ok(Oracle::SOLVED),
            Base::Painted => painted_state(&self.painting),
            Base::Random => Ok(Oracle::from_cube(&scramble::target(&self.seed.0))),
        }
    }

    pub fn state(&self) -> Result<Oracle, String> {
        Ok(after(self.start()?, &self.twists))
    }

    /// The start's colors if some are left open: a painting that fits several states.
    pub fn open_start(&self) -> Option<Painting> {
        if self.base != Base::Painted {
            return None;
        }
        let d = deduced(&self.painting);
        let blank = d.colors.iter().filter(|c| c.is_none()).count();
        (d.problem.is_none() && (1..N_STICKERS).contains(&blank)).then_some(d.colors)
    }

    /// The puzzle to show before the twists. What is painted of an open start is the
    /// colors of a solved puzzle's stickers, and moves with them.
    pub fn shown_start(&self) -> Result<Oracle, String> {
        match self.open_start() {
            Some(_) => Ok(Oracle::SOLVED),
            None => self.start(),
        }
    }
}

/// Where the colors of `painting` end up when its puzzle goes through what takes a solved
/// puzzle to `moved`.
fn carried(painting: &Painting, moved: &Oracle) -> Painting {
    let solved = Oracle::SOLVED.stickers();
    let mut out = [None; N_STICKERS];
    for p in 0..16u8 {
        let g = moved.pieces[usize::from(p)];
        let to = position_index(g.apply(position_vector(p)));
        for axis in 0..4 {
            let from = sticker(p, axis);
            let side = g.apply(solved[from].vector());
            let axis = side.iter().position(|&x| x != 0).expect("a side");
            out[sticker(to, axis)] = painting[from];
        }
    }
    out
}

/// What a search is asked: to solve a state, or to bring it to a goal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub cube: Cube,
    pub goal: Option<Goal>,
}

impl Query {
    /// Whether there is nothing to do.
    pub fn is_met(&self) -> bool {
        match &self.goal {
            Some(goal) => goal.is_met(&Oracle::from_cube(&self.cube)),
            None => self.cube.is_solved(),
        }
    }
}

/// `state` after `twists`.
pub fn after(mut state: Oracle, twists: &[Twist]) -> Oracle {
    for &t in twists {
        state.twist(t);
    }
    state
}

/// Find paths from one state to another.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub from: Endpoint,
    pub to: Endpoint,
}

impl Problem {
    /// The state whose solutions are the paths: `to⁻¹` then `from`, physically. `to`
    /// is normalized, so holding either end differently changes nothing but how the
    /// result is turned. If `to` is open, `from` itself.
    fn difference(&self) -> Result<Oracle, String> {
        let from = self.from.state().map_err(|e| format!("From: {e}"))?;
        if self.to.open_start().is_some() {
            return Ok(from);
        }
        let mut to = self.to.state().map_err(|e| format!("To: {e}"))?;
        to.normalize();
        Ok(to.inverse().then(&from))
    }

    /// What to give the solvers. The same problem gives the same query however the
    /// whole puzzle is turned at either end.
    pub fn query(&self) -> Result<Query, String> {
        let cube = self.difference()?.to_cube();
        let goal = self.to.open_start().map(|painting| {
            let mut moved = after(Oracle::SOLVED, &self.to.twists);
            moved.normalize();
            Goal::painted(&carried(&painting, &moved))
        });
        Ok(Query { cube, goal })
    }

    /// A solution of [`Problem::query`] as twists of the `from` puzzle as it is held.
    /// It ends with the whole-puzzle rotation that makes it match `to` exactly, unless
    /// `to` is solved, when which way up doesn't matter.
    pub fn path(&self, solution: &[Move]) -> Result<Vec<Twist>, String> {
        let frame = self.difference()?.pieces[15];
        let mut path: Vec<Twist> = solution
            .iter()
            .map(|m| m.twist().conjugated(frame))
            .collect();
        if let Some(painting) = self.to.open_start() {
            let end = after(self.from.state()?, &path);
            let goal = Goal::painted(&carried(&painting, &after(Oracle::SOLVED, &self.to.twists)));
            let turns = goal.rotations(&end).map(rotation_twists);
            path.extend(turns.min_by_key(Vec::len).unwrap_or_default());
            return Ok(path);
        }
        let to = self.to.state()?;
        if !to.is_solved() {
            let end = after(self.from.state()?, &path);
            // `end` is `to` turned by one rotation of the whole puzzle.
            let turned = to.inverse().then(&end);
            path.extend(rotation_twists(turned.pieces[0].inverse()));
        }
        Ok(path)
    }

    /// Becomes the problem of finding twists that lead to `end` from solved.
    pub fn reach(&mut self, end: End) {
        let e = end.of(self).clone();
        self.from.base = Base::Solved;
        self.from.twists.clear();
        self.to.copy_start(&e);
        self.to.twists = e.twists;
    }

    pub fn swap(&mut self) {
        std::mem::swap(&mut self.from, &mut self.to);
    }

    /// Becomes the problem of finding shorter twists that do what `end`'s do.
    pub fn shorten(&mut self, end: End) {
        let e = end.of(self).clone();
        self.from.copy_start(&e);
        self.from.twists.clear();
        self.to.copy_start(&e);
        self.to.twists = e.twists;
    }
}

/// [`deduce`], remembered: it is asked for several times a frame.
pub fn deduced(painting: &Painting) -> Deduction {
    static CACHE: Mutex<Option<HashMap<Painting, Deduction>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(d) = cache.get(painting) {
        return d.clone();
    }
    if cache.len() > 64 {
        cache.clear();
    }
    let d = deduce(painting);
    cache.insert(*painting, d.clone());
    d
}

/// The state a painting shows, with forced colors filled in, or what is missing
/// or wrong.
pub fn painted_state(painting: &Painting) -> Result<Oracle, String> {
    let d = deduced(painting);
    if let Some(e) = d.problem {
        return Err(capitalized(&e.to_string()));
    }
    let left = d.colors.iter().filter(|c| c.is_none()).count();
    if left == N_STICKERS {
        return Err("Nothing is painted yet".to_owned());
    }
    if left > 0 {
        return Err(format!(
            "{left} sticker{} still to paint",
            if left == 1 { "" } else { "s" }
        ));
    }
    let colors = d.colors.map(|c| c.expect("all painted"));
    Oracle::from_stickers(&colors).map_err(|e| capitalized(&e.to_string()))
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Paintings kept as a letter per sticker.
mod painting_text {
    use hypersolve_core::Face;
    use hypersolve_core::stickers::{N_STICKERS, Painting};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(p: &Painting, s: S) -> Result<S::Ok, S::Error> {
        let text: String = p.iter().map(|c| c.map_or('.', Face::symbol)).collect();
        s.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Painting, D::Error> {
        let text = String::deserialize(d)?;
        let cells: Vec<Option<Face>> = text
            .chars()
            .map(|c| match c {
                '.' => Ok(None),
                c => Face::from_symbol(c).map(Some).ok_or(c),
            })
            .collect::<Result<_, _>>()
            .map_err(|c| serde::de::Error::custom(format!("bad sticker {c:?}")))?;
        cells.try_into().map_err(|v: Vec<_>| {
            serde::de::Error::custom(format!("{} stickers, not {N_STICKERS}", v.len()))
        })
    }
}

/// Seeds kept as text in saved problems. They were once kept as bytes.
mod seed_text {
    use hypersolve::scramble::{SEED_BYTES, Seed};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(seed: &Seed, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(seed)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Seed, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Text(String),
            Bytes([u8; SEED_BYTES]),
        }
        match Saved::deserialize(d)? {
            Saved::Text(text) => text.parse().map_err(serde::de::Error::custom),
            // None was drawn yet.
            Saved::Bytes(bytes) if bytes == [0; SEED_BYTES] => Ok(super::new_seed()),
            Saved::Bytes(bytes) => Ok(Seed(Box::new(bytes))),
        }
    }
}

/// Twists kept as text in saved problems.
mod twists_text {
    use hypersolve_core::Twist;
    use hypersolve_core::notation::parse_sequence;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::state::format_twists;

    pub fn serialize<S: Serializer>(twists: &[Twist], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format_twists(twists))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Twist>, D::Error> {
        let text = String::deserialize(d)?;
        parse_sequence(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::moves::to_moves;
    use hypersolve_core::notation::parse_sequence;

    fn end(text: &str) -> Endpoint {
        Endpoint {
            twists: parse_sequence(text).unwrap(),
            ..Endpoint::default()
        }
    }

    const ENDS: [&str; 5] = ["", "RU", "xy RU LF2 yw", "LF OB2 zw DR xw", "IU xz2 BO UF"];

    /// Any solution of the cube, as a path, leads from one end to the other,
    /// however either is held: exactly, or to solved whichever way up.
    #[test]
    fn paths_lead_from_one_end_to_the_other() {
        for f in ENDS {
            for t in ENDS {
                let p = Problem {
                    from: end(f),
                    to: end(t),
                };
                let solution = known_solution(&p.query().unwrap().cube, &p);
                let path = p.path(&solution).unwrap();
                let got = after(p.from.state().unwrap(), &path);
                let want = p.to.state().unwrap();
                if want.is_solved() {
                    assert!(got.is_solved(), "{f:?} to {t:?}");
                } else {
                    assert_eq!(got, want, "{f:?} to {t:?}");
                }
            }
        }
    }

    /// A solution of `cube`, made by undoing the twists that make the difference.
    fn known_solution(cube: &Cube, p: &Problem) -> Vec<Move> {
        let mut to = p.to.state().unwrap();
        let held = to.normalize();
        // `to` normalized is its twists, then the rotation that undoes how it is held.
        let mut twists: Vec<Twist> = rotation_twists(held);
        twists.extend(p.to.twists.iter().rev().map(Twist::inverse));
        twists.extend(p.from.twists.iter().copied());
        let (moves, _) = to_moves(twists);
        let solution: Vec<Move> = moves.iter().rev().map(|m| m.inverse()).collect();
        assert!(cube.apply_all(solution.iter().copied()).is_solved());
        solution
    }

    /// Turning the whole puzzle at either end leaves the search as it was.
    #[test]
    fn holding_the_puzzle_differently_is_the_same_problem() {
        let p = Problem {
            from: end("RU LF2 BO"),
            to: end("UF"),
        };
        for turn in ["xy", "zw2", "xw yz"] {
            let mut q = p.clone();
            q.from.twists.extend(parse_sequence(turn).unwrap());
            assert_eq!(p.query(), q.query());
            let mut q = p.clone();
            q.to.twists.extend(parse_sequence(turn).unwrap());
            assert_eq!(p.query(), q.query());
        }
    }

    #[test]
    fn shortening_keeps_the_start() {
        let mut e = end("RU RU UF");
        e.base = Base::Random;
        for side in [End::From, End::To] {
            let mut p = Problem::default();
            // The other end's painting survives, though it isn't used.
            p.from.painting[3] = Some(hypersolve_core::Face::O);
            p.to.painting[3] = Some(hypersolve_core::Face::O);
            let paintings = (p.from.painting, p.to.painting);
            let painting = side.of(&p).painting;
            *side.of_mut(&mut p) = Endpoint {
                painting,
                ..e.clone()
            };
            p.shorten(side);
            assert_eq!((p.from.painting, p.to.painting), paintings);
            assert_eq!(p.from.start(), e.start());
            assert_eq!(p.to.state(), e.state());
            // The distance is that of the twists alone.
            let mut alone = Problem {
                from: end("RU RU UF"),
                ..Problem::default()
            };
            alone.shorten(End::From);
            assert_eq!(p.query(), alone.query());
        }
    }

    #[test]
    fn paintings_give_states_or_say_what_is_missing() {
        let o = after(Oracle::SOLVED, &parse_sequence("LF OB IU2 xw").unwrap());
        let mut e = Endpoint {
            base: Base::Painted,
            painting: o.stickers().map(Some),
            ..Endpoint::default()
        };
        assert_eq!(e.state(), Ok(o));
        e.painting = [None; N_STICKERS];
        assert!(e.state().unwrap_err().contains("Nothing"));
        e.painting[3] = Some(hypersolve_core::Face::O);
        assert!(e.state().unwrap_err().contains("63 stickers"));
    }

    /// An open painting moves with the twists after it, as the states it fits do.
    #[test]
    fn twists_carry_an_open_painting() {
        let twists = parse_sequence("RU IF2 xy OB").unwrap();
        let shown = after(Oracle::SOLVED, &parse_sequence("LF UO BR").unwrap());
        let mut painting = shown.stickers().map(Some);
        for blank in painting.iter_mut().step_by(2) {
            *blank = None;
        }
        let moved = carried(&painting, &after(Oracle::SOLVED, &twists));
        let colors = after(shown, &twists).stickers();
        assert_eq!(moved.iter().flatten().count(), 32);
        for (want, got) in moved.iter().zip(colors) {
            assert!(want.is_none_or(|c| c == got));
        }
    }

    /// A path to an open painting ends held as it is painted.
    #[test]
    fn paths_lead_to_an_open_painting() {
        let mut p = Problem::default();
        let shown = after(Oracle::SOLVED, &parse_sequence("RU LF xw").unwrap());
        p.to.base = Base::Painted;
        p.to.painting = std::array::from_fn(|i| (i < 32).then(|| shown.stickers()[i]));
        assert!(p.to.start().is_err());
        p.from = end("RU LF yz IU");
        p.to.twists = parse_sequence("OB xy").unwrap();
        let query = p.query().unwrap();
        assert!(!query.is_met());
        // From is one twist away from RU LF, and To's twists lead one farther.
        let goal = query.goal.as_ref().unwrap();
        let all = || Move::all();
        let start = query.cube;
        let solution = all()
            .flat_map(|a| all().map(move |b| [a, b]))
            .find(|s| goal.is_met(&Oracle::from_cube(&start.apply_all(s.iter().copied()))))
            .expect("two twists do it");
        let path = p.path(&solution).unwrap();
        let end = after(p.from.state().unwrap(), &path);
        let want = carried(&p.to.painting, &after(Oracle::SOLVED, &p.to.twists));
        for (want, got) in want.iter().zip(end.stickers()) {
            assert!(want.is_none_or(|c| c == got));
        }
        // Turning either end as a whole is the same problem.
        for end in [End::From, End::To] {
            let mut q = p.clone();
            end.of_mut(&mut q)
                .twists
                .extend(parse_sequence("zw xy").unwrap());
            assert_eq!(q.query(), Ok(query.clone()));
        }
    }

    #[test]
    fn problems_save_and_load() {
        let mut p = Problem {
            from: end("RU xy"),
            ..Problem::default()
        };
        p.to.base = Base::Random;
        p.to.painting[3] = Some(hypersolve_core::Face::O);
        // eframe keeps app data as RON.
        let text = ron::ser::to_string(&p).unwrap();
        assert_eq!(ron::from_str::<Problem>(&text).unwrap(), p);

        // Seeds were bytes once.
        let bytes: [u8; SEED_BYTES] = std::array::from_fn(|i| i as u8);
        let old = format!(
            "(to:(base:Random,seed:{}))",
            ron::to_string(&bytes).unwrap()
        );
        let p: Problem = ron::from_str(&old).unwrap();
        assert_eq!((p.to.base, &*p.to.seed.0), (Base::Random, &bytes[..]));
    }

    #[test]
    fn reaching_an_end_starts_from_solved() {
        let mut p = Problem {
            from: end("RU xy"),
            to: end("LF"),
        };
        p.from.base = Base::Random;
        for end in [End::From, End::To] {
            let mut q = p.clone();
            q.reach(end);
            assert_eq!(q.from.state(), Ok(Oracle::SOLVED));
            assert_eq!(q.to.state(), end.of(&p).state());
        }
    }

    #[test]
    fn seeds_are_drawn_at_random() {
        let mut e = Endpoint::default();
        let first = e.seed.clone();
        assert_ne!(first, Endpoint::default().seed);
        e.draw_seed();
        assert_ne!(e.seed, first);
    }
}
