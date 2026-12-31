//! The problem: get from one state to another. Each end is a start (solved, painted
//! or random) followed by twists. Either may be left partly open, by a painting with
//! blanks: any state that looks like it will do.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use hypersolve::scramble::{self, SEED_BYTES, Seed};
use hypersolve_core::goal::Towards;
use hypersolve_core::moves::rotation_twists;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{Deduction, N_STICKERS, Painting, deduce, place};
use hypersolve_core::{Cube, Goal, Move, SignedPerm, Twist};
use serde::{Deserialize, Serialize};

use crate::render::geometry::Look;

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

    /// The colors after the twists if some are left open, as the puzzle is held or, if
    /// `normalized`, without the rotations among the twists.
    fn open_look(&self, normalized: bool) -> Option<Painting> {
        let mut moved = after(Oracle::SOLVED, &self.twists);
        if normalized {
            moved.normalize();
        }
        Some(carried(&self.open_start()?, &moved))
    }

    /// What it looks like after the twists, with only what is painted of a painting. `None`
    /// if there is nothing.
    pub fn look(&self) -> Option<Painting> {
        if self.base != Base::Painted {
            return Some(self.state().ok()?.stickers().map(Some));
        }
        let moved = after(Oracle::SOLVED, &self.twists);
        let look = carried(&self.painting, &moved);
        look.iter().any(Option::is_some).then_some(look)
    }

    /// Becomes a painting of what it looks like.
    pub fn make_painting(&mut self) {
        if let Some(look) = self.look() {
            self.base = Base::Painted;
            self.painting = look;
            self.twists.clear();
        }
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

/// `state` after `twists`.
pub fn after(mut state: Oracle, twists: &[Twist]) -> Oracle {
    for &t in twists {
        state.twist(t);
    }
    state
}

/// Where the colors of `painting` end up when its puzzle goes through what takes a solved
/// puzzle to `moved`.
fn carried(painting: &Painting, moved: &Oracle) -> Painting {
    let mut out = [None; N_STICKERS];
    for (i, &color) in painting.iter().enumerate() {
        out[place(moved, i)] = color;
    }
    out
}

/// What a search is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// To solve a state.
    Solve(Cube),
    /// To bring a state to a goal.
    Reach(Cube, Goal),
    /// To bring some state that meets the first goal to one that meets the second.
    Between(Goal, Goal),
}

impl Query {
    /// Whether there is nothing to do.
    pub fn is_met(&self) -> bool {
        match self {
            Query::Solve(cube) => cube.is_solved(),
            Query::Reach(cube, goal) => goal.is_met(&Oracle::from_cube(cube)),
            Query::Between(from, to) => {
                // Asked for every frame, and slow for some paintings.
                static LAST: Mutex<Option<(Query, bool)>> = Mutex::new(None);
                let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
                match &*last {
                    Some((query, met)) if query == self => *met,
                    _ => {
                        let met = from.towards(to).start(&Oracle::SOLVED).is_some();
                        *last = Some((self.clone(), met));
                        met
                    }
                }
            }
        }
    }

    /// Whether an end is open.
    pub fn is_open(&self) -> bool {
        !matches!(self, Query::Solve(_))
    }
}

/// The state whose solutions are the paths: `to⁻¹` then `from`, physically. `to` is
/// normalized, so holding either end differently changes nothing but how the result is
/// turned.
fn difference(from: &Oracle, mut to: Oracle) -> Oracle {
    to.normalize();
    to.inverse().then(from)
}

/// Find paths from one state to another.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub from: Endpoint,
    pub to: Endpoint,
}

/// One of the problem's ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    From,
    To,
}

impl End {
    pub const ALL: [End; 2] = [End::From, End::To];

    pub fn other(self) -> End {
        match self {
            End::From => End::To,
            End::To => End::From,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            End::From => "From",
            End::To => "To",
        }
    }

    pub fn of(self, p: &Problem) -> &Endpoint {
        match self {
            End::From => &p.from,
            End::To => &p.to,
        }
    }

    pub fn of_mut(self, p: &mut Problem) -> &mut Endpoint {
        match self {
            End::From => &mut p.from,
            End::To => &mut p.to,
        }
    }
}

impl Problem {
    /// What to give the solvers. The same problem gives the same query however the
    /// whole puzzle is turned at either end, and so does the problem with its ends swapped
    /// if one of them is open, since the goal is searched for from the other.
    pub fn query(&self) -> Result<Query, String> {
        let from = || self.from.state().map_err(|e| format!("From: {e}"));
        let to = || self.to.state().map_err(|e| format!("To: {e}"));
        let (open_from, open_to) = (self.from.open_look(true), self.to.open_look(true));
        Ok(match (open_from.as_ref(), open_to.as_ref()) {
            (Some(a), Some(b)) => Query::Between(Goal::painted(a), Goal::painted(b)),
            (Some(look), None) => Query::Reach(to()?.to_cube(), Goal::painted(look)),
            (None, Some(look)) => Query::Reach(from()?.to_cube(), Goal::painted(look)),
            (None, None) => Query::Solve(difference(&from()?, to()?).to_cube()),
        })
    }

    /// A solution of [`Problem::query`] as the state it starts from, which is one that looks
    /// like `from` if that is open, and twists of the puzzle as it is held there. They end
    /// with the whole-puzzle rotation that makes it match `to` exactly, unless `to` is
    /// solved, when which way up doesn't matter.
    pub fn route(&self, solution: &[Move]) -> Result<(Oracle, Vec<Twist>), String> {
        let turned = |frame: SignedPerm| solution.iter().map(move |m| m.twist().conjugated(frame));
        // The rotation after which a state looks right that takes the fewest twists.
        let hold = |look: &Painting, state: &Oracle| {
            let goal = Goal::painted(look);
            let holds = goal.rotations(state).map(|r| (rotation_twists(r).len(), r));
            let best = holds.min_by_key(|&(n, _)| n);
            best.map(|(_, r)| r).ok_or("Not a solution".to_owned())
        };
        let (open_from, open_to) = (self.from.open_look(false), self.to.open_look(false));
        if let (Some(from), Some(to)) = (&open_from, &open_to) {
            let frame = after(Oracle::SOLVED, &self.from.twists).pieces[15];
            let mut path: Vec<Twist> = turned(frame).collect();
            let moved = after(Oracle::SOLVED, &path);
            let (start, r) = towards(from, to).start(&moved).ok_or("Not a solution")?;
            path.extend(rotation_twists(r));
            return Ok((start, path));
        }
        if let Some(look) = open_to {
            let from = self.from.state()?;
            let mut path: Vec<Twist> = turned(from.pieces[15]).collect();
            let r = hold(&look, &after(from, &path))?;
            path.extend(rotation_twists(r));
            return Ok((from, path));
        }
        let to = self.to.state()?;
        let (from, mut path) = match open_from {
            Some(look) => {
                // The solution leads from To to a state like From: go back.
                let twists: Vec<Twist> = turned(to.pieces[15]).collect();
                let mut from = after(to, &twists);
                let r = hold(&look, &from)?;
                from.rotate(r);
                let back = twists.iter().rev().map(|t| t.inverse().conjugated(r));
                (from, back.collect())
            }
            None => {
                let from = self.from.state()?;
                let frame = difference(&from, to).pieces[15];
                (from, turned(frame).collect::<Vec<Twist>>())
            }
        };
        if !to.is_solved() {
            let end = after(from, &path);
            // `end` is `to` turned by one rotation of the whole puzzle.
            let turned = to.inverse().then(&end);
            path.extend(rotation_twists(turned.pieces[0].inverse()));
        }
        Ok((from, path))
    }

    /// The twists of [`Problem::route`].
    pub fn path(&self, solution: &[Move]) -> Result<Vec<Twist>, String> {
        self.route(solution).map(|(_, path)| path)
    }

    /// If `from` is open, how to show paths from the state `start` that looks like it: with
    /// what isn't painted pale.
    pub fn filled_in(&self, start: &Oracle) -> Option<Look> {
        let painted = self.from.open_look(false)?;
        Some(Look {
            painting: Oracle::SOLVED.stickers().map(Some),
            pale: std::array::from_fn(|i| painted[place(start, i)].is_none()),
        })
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

/// For checking paths between two paintings, remembered: every path of a list asks for it.
fn towards(from: &Painting, to: &Painting) -> Arc<Towards> {
    type Last = Option<(Painting, Painting, Arc<Towards>)>;
    static LAST: Mutex<Last> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((a, b, towards)) = &*last
        && (a, b) == (from, to)
    {
        return towards.clone();
    }
    let towards = Arc::new(Goal::painted(from).towards(&Goal::painted(to)));
    *last = Some((*from, *to, towards.clone()));
    towards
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
pub mod tests {
    use super::*;
    use hypersolve_core::moves::to_moves;
    use hypersolve_core::notation::parse_sequence;

    /// Solved, then some twists.
    pub fn end(text: &str) -> Endpoint {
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
                let solution = known_solution(&solve(&p), &p);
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

    fn solve(p: &Problem) -> Cube {
        match p.query().unwrap() {
            Query::Solve(cube) => cube,
            q => panic!("{q:?}"),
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
        let Query::Reach(start, goal) = &query else {
            panic!("{query:?}");
        };
        let all = || Move::all();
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

    /// A path from an open painting starts from a state that looks like it, and does as
    /// much for every other: the painted stickers end up where To has them.
    #[test]
    fn paths_lead_from_an_open_painting() {
        for (to, twists) in [("", ""), ("RU xy", "zw OB")] {
            let mut p = Problem {
                to: end(to),
                ..Problem::default()
            };
            let shown = after(p.to.state().unwrap(), &parse_sequence("LF UO yz").unwrap());
            p.from.base = Base::Painted;
            p.from.painting = std::array::from_fn(|i| (i < 32).then(|| shown.stickers()[i]));
            p.from.twists = parse_sequence(twists).unwrap();
            let query = p.query().unwrap();
            let Query::Reach(cube, goal) = &query else {
                panic!("{query:?}");
            };
            let found =
                |s: &[Move]| goal.is_met(&Oracle::from_cube(&cube.apply_all(s.iter().copied())));
            let solution = Move::all()
                .flat_map(|a| Move::all().map(move |b| vec![a, b]))
                .chain(
                    // One more for the twist after the painting.
                    Move::all().flat_map(|a| {
                        Move::all().flat_map(move |b| Move::all().map(move |c| vec![a, b, c]))
                    }),
                )
                .find(|s| found(s))
                .unwrap();
            let (start, path) = p.route(&solution).unwrap();
            let painted = p.from.open_look(false).unwrap();
            for (want, got) in painted.iter().zip(start.stickers()) {
                assert!(want.is_none_or(|c| c == got));
            }
            let last = after(start, &path);
            if to.is_empty() {
                assert!(last.is_solved());
            } else {
                assert_eq!(last, p.to.state().unwrap());
            }
            let look = p.filled_in(&start).unwrap();
            let blank = painted.iter().filter(|c| c.is_none()).count();
            assert_eq!(look.pale.iter().filter(|&&x| x).count(), blank);
            // Pale are the stickers seen where nothing is painted. Pieces and their colors
            // tell where a sticker of the solved puzzle is.
            let stickers = Oracle::SOLVED.stickers();
            for (i, &pale) in look.pale.iter().enumerate() {
                let piece = |s: &[hypersolve_core::Face]| {
                    let mut colors: Vec<u8> = s.iter().map(|&c| c as u8).collect();
                    colors.sort_unstable();
                    colors
                };
                let shown = start.stickers();
                let own = piece(&stickers[i / 4 * 4..][..4]);
                let at = (0..N_STICKERS)
                    .find(|&j| shown[j] == stickers[i] && piece(&shown[j / 4 * 4..][..4]) == own);
                assert_eq!(painted[at.unwrap()].is_none(), pale);
            }
            // The twists do as much for every other state that looks like it.
            let others = Goal::painted(&painted).fillings();
            for _ in 0..20 {
                let other = after(others.random(&mut rand::rng()).unwrap(), &path);
                let moved = after(Oracle::SOLVED, &path);
                let end = last.stickers();
                for (i, _) in painted.iter().enumerate().filter(|(_, c)| c.is_some()) {
                    let at = place(&moved, i);
                    assert_eq!(other.stickers()[at], end[at]);
                }
            }
            // The other way is the same search.
            let mut q = p.clone();
            q.swap();
            assert_eq!(q.query(), Ok(query.clone()));
            assert!(q.route(&solution).is_ok());
        }
    }

    /// Both ends open, held differently: a path starts from a state that looks like From, and
    /// ends at one that looks like To.
    #[test]
    fn paths_lead_from_a_painting_to_another() {
        let painted = |twists: &str, stickers: std::ops::Range<usize>, then: &str| {
            let shown = after(Oracle::SOLVED, &parse_sequence(twists).unwrap()).stickers();
            Endpoint {
                base: Base::Painted,
                painting: std::array::from_fn(|i| stickers.contains(&i).then(|| shown[i])),
                ..end(then)
            }
        };
        let p = Problem {
            from: painted("RU LF xw", 0..30, "OB yz"),
            to: painted("RU LF UO", 20..64, "xy"),
        };
        let query = p.query().unwrap();
        assert!(!query.is_met());
        let Query::Between(from, to) = &query else {
            panic!("{query:?}");
        };
        let towards = from.towards(to);
        let solution = (1..=2)
            .flat_map(|n| {
                (0..92usize.pow(n)).map(move |i| {
                    let digits = (0..n).map(|k| i / 92usize.pow(k) % 92);
                    let moves = digits.map(|m| Move::new(m as u8).unwrap());
                    moves.collect::<Vec<_>>()
                })
            })
            .find(|s| {
                let twists: Vec<Twist> = s.iter().map(|m| m.twist()).collect();
                let moved = after(Oracle::SOLVED, &twists);
                towards.start(&moved).is_some()
            })
            .unwrap();
        let (start, path) = p.route(&solution).unwrap();
        for (e, state) in [(&p.from, start), (&p.to, after(start, &path))] {
            let look = e.open_look(false).unwrap();
            for (want, got) in look.iter().zip(state.stickers()) {
                assert!(want.is_none_or(|c| c == got));
            }
        }
    }

    #[test]
    fn an_end_becomes_a_painting() {
        let mut e = end("RU LF xy");
        let state = e.state().unwrap();
        e.make_painting();
        assert_eq!((e.base, e.twists.len()), (Base::Painted, 0));
        assert_eq!(e.state(), Ok(state));
        // In part, the blanks move with the twists.
        e.painting[..40].fill(None);
        e.twists = parse_sequence("OB").unwrap();
        let shown = e.state().is_err().then(|| e.look().unwrap()).unwrap();
        let moved = after(state, &e.twists).stickers();
        e.make_painting();
        assert_eq!(e.painting, shown);
        assert_eq!(shown.iter().flatten().count(), 24);
        for (want, got) in shown.iter().zip(moved) {
            assert!(want.is_none_or(|c| c == got));
        }
        e.painting = [None; N_STICKERS];
        assert_eq!(e.look(), None);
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
