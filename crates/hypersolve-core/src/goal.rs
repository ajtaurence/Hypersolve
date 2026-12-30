//! Goals that leave some of the puzzle open.
//!
//! A [`Goal`] says which colors each sticker may be, such as a painting with blanks: a
//! state meets it if, turned as a whole in some way, every sticker is one of its colors.

use std::ops::ControlFlow;

use std::sync::LazyLock;

use rand::seq::SliceRandom;

use crate::a4::MUL;
use crate::geometry::{
    Face, N_POSITIONS, SignedPerm, position_frame, position_index, position_vector,
};
use crate::moves::rotation_twists;
use crate::oracle::{Oracle, orientation, orientation_rotation};
use crate::stickers::{
    N_STICKERS, Painting, has_matching, home, piece_colors, sticker, sticker_side,
};
use crate::{A4, Cube};

/// The position that the solver's moves don't touch.
const FIXED: u8 = 15;

/// What the puzzle should look like where it matters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    colors: [Colors; N_STICKERS],
}

/// What may be where in the states that meet a goal, and those that meet another.
#[derive(Clone, Debug)]
pub struct Towards {
    from: [Pieces; N_POSITIONS],
    to: [Pieces; N_POSITIONS],
}

impl Towards {
    /// A state that meets the first goal as it is held, and that twists doing `moved` to a solved
    /// puzzle, then the rotation returned, bring to one that meets the second as it is held. Of the
    /// rotations that do, it is one that takes the fewest twists. `None` if there is no such
    /// state.
    pub fn start(&self, moved: &Oracle) -> Option<(Oracle, SignedPerm)> {
        /// Every rotation, those of the fewest twists first, and what it does to each
        /// position.
        static ROTATIONS: LazyLock<Vec<(SignedPerm, [u8; N_POSITIONS])>> = LazyLock::new(|| {
            let mut all = SignedPerm::rotations().to_vec();
            all.sort_by_key(|&r| rotation_twists(r).len());
            all.iter().map(|&r| (r, bytes_of(&rotated(r)))).collect()
        });
        let moved_bytes = bytes_of(moved);
        ROTATIONS.iter().find_map(|&(r, turn)| {
            // Which piece of the start is brought to each position, and how it is turned.
            let whole = turn.map(|b| after(moved_bytes[usize::from(b & 15)], b));
            let mut both = [NONE; N_POSITIONS];
            for (p, both) in both.iter_mut().enumerate() {
                *both = and(&brought(&self.from, whole[p]), &self.to[p]);
                if *both == NONE {
                    return None;
                }
            }
            let end = some_state(&both)?;
            let mut start = end;
            for (h, g) in start.pieces.iter_mut().enumerate() {
                let at = whole[usize::from(end.position_of(h as u8))] & 15;
                let way = r.compose(moved.pieces[usize::from(at)]);
                *g = way.inverse().compose(*g);
            }
            Some((start, r))
        })
    }
}

/// The states that look like a goal, as it is held.
#[derive(Clone, Debug)]
pub struct Fillings {
    pieces: [Pieces; N_POSITIONS],
}

impl Fillings {
    /// One of them, if there is any. Each can come up, but not all as often.
    pub fn random<R: rand::Rng + ?Sized>(&self, rng: &mut R) -> Option<Oracle> {
        let mut order = Order::default();
        order.homes.shuffle(rng);
        for c in &mut order.classes {
            *c = rng.random_range(0..3);
        }
        let mut bytes = some_bytes(&self.pieces, &order)?;
        // Any other orientation with the same image in C3 does as well.
        for (p, b) in bytes.iter_mut().enumerate() {
            let class = CLASSES.iter().find(|&c| c >> (*b >> 4) & 1 == 1);
            let mut set = self.pieces[p][usize::from(*b & 15)] & class.expect("one of three");
            for _ in 0..rng.random_range(0..set.count_ones()) {
                set &= set - 1;
            }
            *b = *b & 15 | (set.trailing_zeros() as u8) << 4;
        }
        Some(state_of(&bytes))
    }

    /// All of them, or `None` if there are more than `most`.
    pub fn all(&self, most: usize) -> Option<Vec<Oracle>> {
        let mut all = Vec::new();
        let done = visit(&self.pieces, &Order::default(), &mut |bytes| {
            all.push(state_of(bytes));
            match all.len() > most {
                true => ControlFlow::Break(()),
                false => ControlFlow::Continue(()),
            }
        });
        done.is_continue().then_some(all)
    }
}

/// A set of colors: bit `i` for [`Face`] number `i`.
pub type Colors = u8;

/// The most ways to hold the puzzle.
const HOLDS: usize = 192;

/// A set of ways to hold the puzzle.
pub type HoldSet = [u64; HOLDS / 64];

/// A goal seen from a state that should be brought to it, for searching backwards.
///
/// The puzzle is held so that whatever the goal wants at the fixed position is there
/// already, so that no whole-puzzle rotations are needed on the way. There may be several
/// ways to do that. After a sequence of the solver's moves that takes the solved puzzle to
/// `y`, position `p` looks right in the ways [`Backward::matches`] gives for byte `p` of
/// `y`, which doesn't depend on the rest of `y`.
#[derive(Clone, Debug)]
pub struct Backward {
    /// The ways to hold the puzzle, as rotations from how it was.
    pub holds: Vec<SignedPerm>,
    /// What is where in each of them. (Not normalized states: the reference piece may be
    /// anywhere.) Empty if it isn't one state.
    pub starts: Vec<Cube>,
    matches: Vec<[HoldSet; BYTES]>,
    keys: Option<Keys>,
}

/// One more than the largest byte of a [`Cube`]: a piece, and an orientation times 16.
pub const BYTES: usize = 12 * 16;

/// Hashes of what matters about a state, each the sum of an entry for every position's
/// byte.
///
/// They exist if the goal wants the same of a state as it does once every sticker it isn't
/// about is wiped blank. A state that is wiped must then look exactly like the goal.
#[derive(Clone, Debug)]
pub struct Keys {
    /// Of the wiped state on the way to the goal, by position and byte.
    state: Vec<[u128; BYTES]>,
    /// Of what a wiped state must look like for a sequence to end at the goal, by position
    /// and byte of the state that the sequence takes the solved puzzle to.
    wanted: Vec<[u64; BYTES]>,
}

impl Keys {
    /// The key of a state. All of it tells states apart; its low half is what
    /// [`Keys::wanted_before`] gives.
    #[inline]
    pub fn of_state(&self, x: &Cube) -> u128 {
        let parts = self.state.iter().zip(x.bytes());
        parts.fold(0, |k, (part, b)| k.wrapping_add(part[usize::from(b)]))
    }

    /// The low half of the key a state must have for the sequence to `y` to bring it to the
    /// goal.
    #[inline]
    pub fn wanted_before(&self, y: &Cube) -> u64 {
        (0..N_POSITIONS).fold(0, |k, p| k.wrapping_add(self.wanted_part(p, y.bytes()[p])))
    }

    /// The part of [`Keys::wanted_before`] for byte `b` at position `p`.
    #[inline(always)]
    pub fn wanted_part(&self, p: usize, b: u8) -> u64 {
        self.wanted[p][usize::from(b)]
    }
}

const ANY: Colors = Colors::MAX;

/// A random number for `colors` on a sticker (0 for any color).
fn sticker_hash(sticker: usize, colors: Colors) -> u128 {
    if colors == ANY {
        return 0;
    }
    let split_mix = |x: u64| {
        let mut x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ x >> 31
    };
    let x = ((sticker as u64) << 8 | u64::from(colors)) + 1;
    u128::from(split_mix(x)) << 64 | u128::from(split_mix(x + (1 << 32)))
}

impl Goal {
    /// The colors each sticker may be.
    pub fn new(colors: [Colors; N_STICKERS]) -> Goal {
        Goal { colors }
    }

    /// The painted stickers as they are, and any color for the blank ones.
    pub fn painted(painting: &Painting) -> Goal {
        Goal::new(painting.map(|c| c.map_or(ANY, |c| 1 << c as u8)))
    }

    /// Whether `state` looks right as it is held.
    pub fn shows(&self, state: &Oracle) -> bool {
        self.shows_turned(state, SignedPerm::IDENTITY)
    }

    /// Whether `state` looks right once it is rotated by `r`.
    fn shows_turned(&self, state: &Oracle, r: SignedPerm) -> bool {
        (0..N_POSITIONS as u8).all(|h| {
            let g = r.compose(state.pieces[h as usize]);
            let p = position_index(g.apply(position_vector(h)));
            self.takes(p, &piece_colors(g, p))
        })
    }

    /// Whether a piece showing `colors` looks right at position `p`.
    fn takes(&self, p: u8, colors: &[Face; 4]) -> bool {
        (0..4).all(|a| self.colors[sticker(p, a)] >> colors[a] as u8 & 1 == 1)
    }

    /// The rotations of the whole puzzle after which `state` looks right.
    pub fn rotations<'a>(&'a self, state: &'a Oracle) -> impl Iterator<Item = SignedPerm> + 'a {
        let rotations = SignedPerm::rotations().iter().copied();
        rotations.filter(|&r| self.shows_turned(state, r))
    }

    /// Whether `state` meets the goal, turned as a whole in some way.
    pub fn is_met(&self, state: &Oracle) -> bool {
        self.rotations(state).next().is_some()
    }

    /// The states that look right, for picking some at random.
    pub fn fillings(&self) -> Fillings {
        Fillings {
            pieces: self.pieces(),
        }
    }

    /// A state that looks right, filling in at random what is open, if there is one.
    pub fn random_state<R: rand::Rng + ?Sized>(&self, rng: &mut R) -> Option<Oracle> {
        self.fillings().random(rng)
    }

    /// A state that meets this goal, if every other one is as good for getting to `to`, since
    /// all that `to` is about is painted.
    pub fn stand_in(&self, to: &Goal) -> Option<Oracle> {
        let keys = to.keys()?;
        let pieces = self.pieces();
        let alike = pieces.iter().zip(&keys.state).all(|(pieces, keys)| {
            let mut wiped = (0..BYTES as u8)
                .filter(|b| pieces[usize::from(b & 15)] >> (b >> 4) & 1 == 1)
                .map(|b| keys[usize::from(b)]);
            wiped.next().is_some_and(|k| wiped.all(|other| other == k))
        });
        alike.then(|| some_state(&pieces)).flatten()
    }

    /// For checking sequences from states that meet this goal to `to`.
    pub fn towards(&self, to: &Goal) -> Towards {
        Towards {
            from: self.pieces(),
            to: to.pieces(),
        }
    }

    /// The pieces each position may hold in some state that looks right, or at least with
    /// pieces that go to different positions everywhere.
    fn pieces(&self) -> [Pieces; N_POSITIONS] {
        let mut pieces = [NONE; N_POSITIONS];
        for (p, pieces) in pieces.iter_mut().enumerate() {
            for (g, h) in self.choices(p as u8) {
                pieces[usize::from(h)] |= 1 << (byte(g, h, p as u8) >> 4);
            }
        }
        let homes = homes(&pieces);
        for (p, pieces) in pieces.iter_mut().enumerate() {
            for (h, orientations) in pieces.iter_mut().enumerate() {
                let mut homes = homes;
                homes[p] &= 1 << h;
                if !has_matching(&homes) {
                    *orientations = 0;
                }
            }
        }
        pieces
    }

    /// The pieces position `p` may hold, as their rotations and homes.
    fn choices(&self, p: u8) -> Vec<(SignedPerm, u8)> {
        SignedPerm::rotations()
            .iter()
            .filter(|&&g| self.takes(p, &piece_colors(g, p)))
            .map(|&g| (g, home(g, p)))
            .collect()
    }

    /// The goal seen through rotation `r`: states conjugated by it meet it when they met
    /// this one.
    fn turned(&self, r: SignedPerm) -> Goal {
        let turn = |f: Face| Face::from_vector(r.apply(f.vector())).expect("a cell");
        let mut colors = [ANY; N_STICKERS];
        for (i, &may) in self.colors.iter().enumerate() {
            let p = position_index(r.apply(position_vector((i / 4) as u8)));
            let side = turn(sticker_side(i));
            if may != ANY {
                colors[sticker(p, side.axis().index())] = Face::ALL
                    .into_iter()
                    .filter(|&f| may >> f as u8 & 1 == 1)
                    .fold(0, |c, f| c | 1 << turn(f) as u8);
            }
        }
        Goal { colors }
    }

    /// The rotation that brings the position with the fewest choices to the fixed one.
    fn anchor_turn(&self) -> SignedPerm {
        let anchor = (0..N_POSITIONS as u8)
            .min_by_key(|&p| self.choices(p).len())
            .expect("positions");
        turn_to_fixed(anchor)
    }

    /// The goal as seen from any state that meets `from`. That a position looks right then
    /// means that a piece could be there that does for both, whatever the other positions
    /// hold, so sequences found this way need checking ([`Goal::towards`]).
    pub fn backward_from(&self, from: &Goal) -> Backward {
        let turns = SignedPerm::rotations();
        let turn_bytes: Vec<_> = turns.iter().map(|&r| bytes_of(&rotated(r))).collect();
        // The ways to hold `from` in which position `p` looks right.
        let holds = |from: &[Pieces; N_POSITIONS], to: &[Pieces; N_POSITIONS], p: usize| {
            let fits = |&i: &usize| and(&brought(from, turn_bytes[i][p]), &to[p]) != NONE;
            (0..turns.len()).filter(fits).collect::<Vec<_>>()
        };
        let (a, b) = (from.pieces(), self.pieces());
        let anchor = (0..N_POSITIONS)
            .min_by_key(|&p| holds(&a, &b, p).len())
            .expect("positions");
        let turn = turn_to_fixed(anchor as u8);
        let (from, to) = (from.turned(turn).pieces(), self.turned(turn).pieces());
        let holds = holds(&from, &to, usize::from(FIXED));
        let mut matches = vec![[[0; 3]; BYTES]; N_POSITIONS];
        for (i, &hold) in holds.iter().enumerate() {
            let held: [Pieces; N_POSITIONS] =
                std::array::from_fn(|p| brought(&from, turn_bytes[hold][p]));
            for (matches, to) in matches.iter_mut().zip(&to) {
                for (b, matches) in matches.iter_mut().enumerate() {
                    if and(&brought(&held, b as u8), to) != NONE {
                        matches[i / 64] |= 1 << (i % 64);
                    }
                }
            }
        }
        Backward {
            holds: holds.iter().map(|&i| turns[i].compose(turn)).collect(),
            starts: Vec::new(),
            matches,
            keys: None,
        }
    }

    /// The goal as seen from `state`.
    pub fn backward(&self, state: &Oracle) -> Backward {
        let turn = self.anchor_turn();
        let goal = self.turned(turn);
        let state = state.conjugate(turn);
        let mut allowed = [[false; BYTES]; N_POSITIONS];
        for p in 0..N_POSITIONS as u8 {
            for (g, h) in goal.choices(p) {
                allowed[p as usize][usize::from(byte(g, h, p))] = true;
            }
        }
        let mut holds = Vec::new();
        let mut starts = Vec::new();
        let mut matches = vec![[[0; 3]; BYTES]; N_POSITIONS];
        for (i, (g, h)) in goal.choices(FIXED).into_iter().enumerate() {
            let hold = g.compose(state.pieces[h as usize].inverse());
            let mut held = state;
            held.rotate(hold);
            let at = Cube::from_bytes_unchecked(bytes_of(&held));
            for (p, matches) in matches.iter_mut().enumerate() {
                for (b, matches) in matches.iter_mut().enumerate() {
                    // Only position `p` of the result is looked at.
                    let mut y = [0; N_POSITIONS];
                    y[p] = b as u8;
                    let result = at.then(&Cube::from_bytes_unchecked(y)).bytes()[p];
                    if allowed[p][usize::from(result)] {
                        matches[i / 64] |= 1 << (i % 64);
                    }
                }
            }
            holds.push(hold.compose(turn));
            starts.push(at);
        }
        Backward {
            holds,
            starts,
            matches,
            keys: goal.keys(),
        }
    }

    /// The colors that matter on each piece, as the sets the goal gives them in, if every
    /// piece can only go where the goal wants those.
    fn labels(&self) -> Option<[Vec<Colors>; N_POSITIONS]> {
        let sets = |p: usize| {
            let mut sets: Vec<Colors> = self.colors[4 * p..4 * p + 4]
                .iter()
                .copied()
                .filter(|&c| c != ANY)
                .collect();
            sets.sort_unstable();
            sets
        };
        let mut kinds: Vec<(Vec<Colors>, usize)> = Vec::new();
        for p in 0..N_POSITIONS {
            let sets = sets(p);
            match kinds.iter_mut().find(|(k, _)| *k == sets) {
                Some((_, n)) => *n += 1,
                None => kinds.push((sets, 1)),
            }
        }
        // A piece has one color of an axis, so it must be clear which one a set is about.
        let mut all: Vec<Colors> = kinds.iter().flat_map(|(k, _)| k).copied().collect();
        all.sort_unstable();
        all.dedup();
        let one_axis = |c: Colors| {
            let mut axes = Face::ALL
                .into_iter()
                .filter(|&f| c >> f as u8 & 1 == 1)
                .map(Face::axis);
            axes.next().is_some_and(|a| axes.all(|b| a == b))
        };
        if !all.iter().all(|&c| one_axis(c))
            || all
                .iter()
                .enumerate()
                .any(|(i, a)| all[..i].iter().any(|b| a & b != 0))
        {
            return None;
        }
        let colors = |h: u8| {
            piece_colors(SignedPerm::IDENTITY, h)
                .iter()
                .fold(0, |c, &f| c | 1 << f as u8)
        };
        let mut labels: [Option<Vec<Colors>>; N_POSITIONS] = Default::default();
        while !kinds.is_empty() {
            // As many pieces that could go to these positions as there are: they must.
            let (i, fit) = kinds.iter().enumerate().find_map(|(i, (sets, n))| {
                let fit: Vec<u8> = (0..N_POSITIONS as u8)
                    .filter(|&h| labels[h as usize].is_none())
                    .filter(|&h| sets.iter().all(|c| c & colors(h) != 0))
                    .collect();
                (fit.len() == *n).then_some((i, fit))
            })?;
            let (sets, _) = kinds.swap_remove(i);
            for h in fit {
                labels[h as usize] = Some(sets.clone());
            }
        }
        Some(labels.map(|l| l.expect("every piece goes somewhere")))
    }

    fn keys(&self) -> Option<Keys> {
        let labels = self.labels()?;
        let mut keys = Keys {
            state: vec![[0; BYTES]; N_POSITIONS],
            wanted: vec![[0; BYTES]; N_POSITIONS],
        };
        for p in 0..N_POSITIONS as u8 {
            for b in 0..BYTES as u8 {
                let h = b & 15;
                let g = rotation(b, p);
                let mut state = 0u128;
                for (a, f) in piece_colors(g, p).into_iter().enumerate() {
                    let label = labels[h as usize].iter().find(|&&c| c >> f as u8 & 1 == 1);
                    state = state
                        .wrapping_add(sticker_hash(sticker(p, a), label.copied().unwrap_or(ANY)));
                }
                keys.state[p as usize][usize::from(b)] = state;
                // The sequence moves what is at position `h` to `p`, turning it by `g`.
                let mut wanted = 0u64;
                for a in 0..4 {
                    let side = g.inverse().apply(sticker_side(sticker(p, a)).vector());
                    let side = Face::from_vector(side).expect("a cell");
                    wanted = wanted.wrapping_add(sticker_hash(
                        sticker(h, side.axis().index()),
                        self.colors[sticker(p, a)],
                    ) as u64);
                }
                keys.wanted[p as usize][usize::from(b)] = wanted;
            }
        }
        Some(keys)
    }
}

/// Pieces that may be at a position: by home, a bit for each orientation.
type Pieces = [u16; N_POSITIONS];

const NONE: Pieces = [0; N_POSITIONS];

fn and(a: &Pieces, b: &Pieces) -> Pieces {
    std::array::from_fn(|h| a[h] & b[h])
}

/// The homes of the pieces that may be at each position.
fn homes(pieces: &[Pieces; N_POSITIONS]) -> [u16; N_POSITIONS] {
    let mask = |p: &Pieces| (0..N_POSITIONS).fold(0, |m, h| m | u16::from(p[h] != 0) << h);
    pieces.each_ref().map(mask)
}

/// The byte of a piece that has byte `b` where it is, once it is moved as byte `way` says.
fn after(b: u8, way: u8) -> u8 {
    b & 15 | MUL[usize::from(way >> 4)][usize::from(b >> 4)] << 4
}

/// The pieces that may be where a move brings what is at another position, as byte `way`
/// says.
fn brought(from: &[Pieces; N_POSITIONS], way: u8) -> Pieces {
    /// Sets of orientations, each turned by an orientation.
    static TURNED: LazyLock<Vec<[u16; 1 << 12]>> = LazyLock::new(|| {
        let turned = |by: u8, set: usize| {
            (0..12u8)
                .filter(|o| set >> o & 1 == 1)
                .fold(0, |s, o| s | 1 << (after(o << 4, by << 4) >> 4))
        };
        (0..12)
            .map(|by| std::array::from_fn(|set| turned(by, set)))
            .collect()
    });
    let turned = &TURNED[usize::from(way >> 4)];
    from[usize::from(way & 15)].map(|set| turned[usize::from(set)])
}

/// The orientations with each image in C3.
const CLASSES: [u16; 3] = {
    let mut classes = [0; 3];
    let mut o = 0;
    while let Some(a) = A4::new(o) {
        classes[a.c3() as usize] |= 1 << o;
        o += 1;
    }
    classes
};

/// What to try first in [`some_bytes`].
struct Order {
    homes: [u8; N_POSITIONS],
    /// Of [`CLASSES`], at each position.
    classes: [usize; N_POSITIONS],
}

impl Default for Order {
    fn default() -> Order {
        Order {
            homes: std::array::from_fn(|h| h as u8),
            classes: [0; N_POSITIONS],
        }
    }
}

/// A state with one of `pieces` at each position, if there is one.
fn some_state(pieces: &[Pieces; N_POSITIONS]) -> Option<Oracle> {
    some_bytes(pieces, &Order::default()).map(|b| state_of(&b))
}

/// The state with the piece at each position that its byte says.
fn state_of(bytes: &[u8; N_POSITIONS]) -> Oracle {
    let mut state = Oracle::SOLVED;
    for (p, &b) in bytes.iter().enumerate() {
        state.pieces[usize::from(b & 15)] = rotation(b, p as u8);
    }
    state
}

/// A byte of `pieces` for each position that make a state, if there are any.
fn some_bytes(pieces: &[Pieces; N_POSITIONS], order: &Order) -> Option<[u8; N_POSITIONS]> {
    let mut found = None;
    let _ = visit(pieces, order, &mut |bytes| {
        found = Some(*bytes);
        ControlFlow::Break(())
    });
    found
}

/// Calls `each` with every choice of a byte of `pieces` for each position that makes a state,
/// until it breaks.
fn visit(
    pieces: &[Pieces; N_POSITIONS],
    order: &Order,
    each: &mut dyn FnMut(&[u8; N_POSITIONS]) -> ControlFlow<()>,
) -> ControlFlow<()> {
    /// Fills in the positions from `p` on, and returns whether that can be done. All that
    /// matters about those before is which pieces they took, whether that is an odd
    /// permutation so far, and the sum of their orientations in C3. `failed` has a bit for
    /// each of the last two, by the pieces taken, so nothing is tried in vain twice.
    fn fill(
        pieces: &[Pieces; N_POSITIONS],
        order: &Order,
        (p, used, odd, turned): (usize, u16, bool, usize),
        failed: &mut [u8],
        bytes: &mut [u8; N_POSITIONS],
        each: &mut dyn FnMut(&[u8; N_POSITIONS]) -> ControlFlow<()>,
    ) -> ControlFlow<(), bool> {
        if p == N_POSITIONS {
            let fits = !odd && turned == 0;
            if fits {
                each(bytes)?;
            }
            return ControlFlow::Continue(fits);
        }
        let bit = 1 << (3 * usize::from(odd) + turned);
        if failed[usize::from(used)] & bit != 0 {
            return ControlFlow::Continue(false);
        }
        let mut any = false;
        for h in order.homes.into_iter().filter(|h| used >> h & 1 == 0) {
            let odd = odd ^ ((used >> h).count_ones() % 2 == 1);
            for c in (0..3).map(|c| (c + order.classes[p]) % 3) {
                let mut o = pieces[p][usize::from(h)] & CLASSES[c];
                while o != 0 {
                    bytes[p] = h | (o.trailing_zeros() as u8) << 4;
                    o &= o - 1;
                    let next = (p + 1, used | 1 << h, odd, (turned + c) % 3);
                    if !fill(pieces, order, next, failed, bytes, each)? {
                        // Nor with another orientation in the same class.
                        break;
                    }
                    any = true;
                }
            }
        }
        if !any {
            failed[usize::from(used)] |= bit;
        }
        ControlFlow::Continue(any)
    }
    // Most impossible ones are told by this alone.
    if has_matching(&homes(pieces)) {
        let mut bytes = [0; N_POSITIONS];
        let start = (0, 0, false, 0);
        fill(pieces, order, start, &mut [0; 1 << 16], &mut bytes, each)?;
    }
    ControlFlow::Continue(())
}

/// What is at each position, as bytes of a [`Cube`] (not normalized).
fn bytes_of(state: &Oracle) -> [u8; N_POSITIONS] {
    let mut at = [0; N_POSITIONS];
    for h in 0..N_POSITIONS as u8 {
        let p = state.position_of(h);
        at[usize::from(p)] = byte(state.pieces[usize::from(h)], h, p);
    }
    at
}

/// The solved puzzle, turned as a whole.
fn rotated(r: SignedPerm) -> Oracle {
    let mut state = Oracle::SOLVED;
    state.rotate(r);
    state
}

/// A rotation that brings position `p` to the fixed one.
fn turn_to_fixed(p: u8) -> SignedPerm {
    let mut rotations = SignedPerm::rotations().iter();
    *rotations
        .find(|r| position_index(r.apply(position_vector(p))) == FIXED)
        .expect("rotations reach every position")
}

/// The byte of a [`Cube`] for the piece with home `h` and rotation `g` at position `p`.
fn byte(g: SignedPerm, h: u8, p: u8) -> u8 {
    h | orientation(g, h, p).index() << 4
}

/// The rotation of the piece that byte `b` puts at position `p`.
fn rotation(b: u8, p: u8) -> SignedPerm {
    position_frame(p)
        .compose(orientation_rotation(
            A4::new(b >> 4).expect("an orientation"),
        ))
        .compose(position_frame(b & 15).inverse())
}

impl Backward {
    /// The ways to hold the puzzle in which position `p` looks right, if a sequence moves
    /// to it what byte `b` says.
    #[inline]
    pub fn matches(&self, p: usize, b: u8) -> &HoldSet {
        &self.matches[p][usize::from(b)]
    }

    /// Hashes of what matters, if the goal allows it.
    pub fn keys(&self) -> Option<&Keys> {
        self.keys.as_ref()
    }

    /// Whether anything is wanted at position `p`.
    pub fn is_wanted(&self, p: usize) -> bool {
        let all = self.all();
        self.matches[p].iter().any(|m| *m != all)
    }

    /// Every way to hold the puzzle.
    pub fn all(&self) -> HoldSet {
        let mut all = [0; 3];
        for i in 0..self.holds.len() {
            all[i / 64] |= 1 << (i % 64);
        }
        all
    }

    /// The ways to hold the puzzle in which it all looks right after `y`.
    pub fn holds_after(&self, y: &Cube) -> HoldSet {
        let mut left = self.all();
        for (p, &b) in y.bytes().iter().enumerate() {
            for (l, m) in left.iter_mut().zip(self.matches(p, b)) {
                *l &= m;
            }
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Move;
    use rand::{Rng, SeedableRng};

    /// Turning the whole puzzle keeps what twists can't change, which [`some_bytes`] goes by.
    #[test]
    fn rotations_are_even() {
        for &r in SignedPerm::rotations() {
            let bytes = bytes_of(&rotated(r));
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
            assert!(state.to_cube().validate().is_ok());
            for (p, b) in bytes_of(&state).into_iter().enumerate() {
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
            for (p, b) in bytes_of(&state).into_iter().enumerate() {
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
            let all: std::collections::HashSet<_> = all.iter().map(bytes_of).collect();
            assert_eq!(all.len(), ways);
            for _ in 0..100 {
                assert!(all.contains(&bytes_of(&fillings.random(&mut rng).unwrap())));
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
}
