//! A goal as a backward search sees it.

use super::pieces::{NONE, Pieces, and, brought, turn_to_fixed};
use super::{ANY, Colors, FIXED, Goal};
use crate::Cube;
use crate::geometry::{Face, N_POSITIONS, SignedPerm};
use crate::oracle::{Oracle, piece_byte, piece_rotation};
use crate::stickers::{piece_colors, sticker, sticker_side};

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
    pub(super) keys: Option<Keys>,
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
    pub(super) state: Vec<[u128; BYTES]>,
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
    /// The goal as seen from any state that meets `from`. That a position looks right then
    /// means that a piece could be there that does for both, whatever the other positions
    /// hold, so sequences found this way need checking ([`Goal::towards`]).
    pub fn backward_from(&self, from: &Goal) -> Backward {
        let turns = SignedPerm::rotations();
        let turn_bytes: Vec<_> = turns.iter().map(|&r| Oracle::rotated(r).bytes()).collect();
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
                allowed[p as usize][usize::from(piece_byte(g, h, p))] = true;
            }
        }
        let mut holds = Vec::new();
        let mut starts = Vec::new();
        let mut matches = vec![[[0; 3]; BYTES]; N_POSITIONS];
        for (i, (g, h)) in goal.choices(FIXED).into_iter().enumerate() {
            let hold = g.compose(state.pieces[h as usize].inverse());
            let mut held = state;
            held.rotate(hold);
            let at = Cube::from_bytes_unchecked(held.bytes());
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

    pub(super) fn keys(&self) -> Option<Keys> {
        let labels = self.labels()?;
        let mut keys = Keys {
            state: vec![[0; BYTES]; N_POSITIONS],
            wanted: vec![[0; BYTES]; N_POSITIONS],
        };
        for p in 0..N_POSITIONS as u8 {
            for b in 0..BYTES as u8 {
                let h = b & 15;
                let g = piece_rotation(b, p);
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
