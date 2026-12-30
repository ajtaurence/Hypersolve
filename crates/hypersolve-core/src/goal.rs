//! Goals that leave some of the puzzle open.
//!
//! A [`Goal`] says which colors each sticker may be, such as a painting with blanks: a
//! state meets it if, turned as a whole in some way, every sticker is one of its colors.

use std::time::{Duration, Instant};

use rand::seq::SliceRandom;

use crate::geometry::{
    Face, N_POSITIONS, SignedPerm, position_frame, position_index, position_vector,
};
use crate::oracle::{Oracle, orientation, orientation_rotation};
use crate::stickers::{
    ByHome, N_STICKERS, Painting, Search, home, piece_colors, sticker, sticker_side,
};
use crate::{A4, Cube};

/// The position that the solver's moves don't touch.
const FIXED: u8 = 15;

/// What the puzzle should look like where it matters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    colors: [Colors; N_STICKERS],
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
    /// anywhere.)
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

    /// A state that looks right, filling in at random what is open. `None` if there is none,
    /// or in contrived cases if none was found in time.
    pub fn random_state<R: rand::Rng + ?Sized>(&self, rng: &mut R) -> Option<Oracle> {
        let mut by_home: ByHome = Default::default();
        for (p, by_home) in by_home.iter_mut().enumerate() {
            for (g, h) in self.choices(p as u8) {
                by_home[h as usize].push(g);
            }
            for rotations in by_home {
                rotations.shuffle(rng);
            }
        }
        let mut search = Search::new(&by_home, Instant::now() + Duration::from_millis(40));
        search.order.shuffle(rng);
        if search.run() != Some(true) {
            return None;
        }
        let mut state = Oracle::SOLVED;
        for (g, h) in search.chosen.iter().flatten() {
            state.pieces[*h as usize] = *g;
        }
        Some(state)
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
        *SignedPerm::rotations()
            .iter()
            .find(|r| position_index(r.apply(position_vector(anchor))) == FIXED)
            .expect("rotations reach every position")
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
            let mut at = [0; N_POSITIONS];
            for h in 0..N_POSITIONS as u8 {
                let p = held.position_of(h);
                at[p as usize] = byte(held.pieces[h as usize], h, p);
            }
            let at = Cube::from_bytes_unchecked(at);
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
