//! A goal as a backward search sees it.

use super::pieces::{NONE, Pieces, and, brought, choices, turn_to_fixed};
use super::{ANY, Colors, FIXED, Goal};
use crate::Cube;
use crate::cube::{THEN_BYTE, then};
use crate::geometry::{N_POSITIONS, SignedPerm};
use crate::puzzle::{Pose, Puzzle, piece_rotation, rotated};
use crate::stickers::{N_STICKERS, sticker, sticker_side};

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
    /// What is where in each of them. Empty if it isn't one state.
    pub starts: Vec<Held>,
    matches: Vec<[HoldSet; BYTES]>,
    pub(super) keys: Option<Keys>,
}

/// The bytes of a [`Cube`] that is held some way: the reference piece may be anywhere.
#[derive(Copy, Clone, Debug)]
pub struct Held(Pose);

impl Held {
    /// The state reached by doing `next` after this.
    #[inline]
    pub fn then(&self, next: &Cube) -> Held {
        Held(then(&self.0, &next.bytes()))
    }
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
    pub fn of_state(&self, x: &Held) -> u128 {
        let parts = self.state.iter().zip(x.0);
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

/// The sticker of home `h` that rotation `g` brings to axis `a` of position `p`.
fn origin(g: SignedPerm, h: u8, p: u8, a: usize) -> usize {
    let side = g.inverse().face(sticker_side(sticker(p, a)));
    sticker(h, side.axis().index())
}

impl Goal {
    /// The goal as seen from any state that meets `from`. That a position looks right then
    /// means that a piece could be there that does for both, whatever the other positions
    /// hold, so sequences found this way need checking ([`Goal::towards`]).
    pub fn backward_from(&self, from: &Goal) -> Backward {
        let turns = SignedPerm::rotations();
        let turn_bytes: Vec<_> = turns.iter().map(|&r| rotated(r)).collect();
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
    pub fn backward(&self, state: &Puzzle) -> Backward {
        let turn = turn_to_fixed(self.anchor());
        let goal = self.turned(turn);
        let state = state.conjugate(turn);
        let (pieces, pose) = (state.pieces(), state.pose());
        let allowed = goal.allowed();
        let mut holds = Vec::new();
        let mut starts = Vec::new();
        let mut matches = vec![[[0; 3]; BYTES]; N_POSITIONS];
        for (i, (g, h)) in choices(FIXED, &allowed[usize::from(FIXED)]).enumerate() {
            let hold = g.compose(pieces[usize::from(h)].inverse());
            let held = then(&pose, &rotated(hold));
            for (p, matches) in matches.iter_mut().enumerate() {
                for (b, matches) in matches.iter_mut().enumerate() {
                    let result = THEN_BYTE[b >> 4][usize::from(held[b & 15])];
                    if allowed[p][usize::from(result & 15)] >> (result >> 4) & 1 == 1 {
                        matches[i / 64] |= 1 << (i % 64);
                    }
                }
            }
            holds.push(hold.compose(turn));
            starts.push(Held(held));
        }
        Backward {
            holds,
            starts,
            matches,
            keys: goal.keys(),
        }
    }

    /// What the goal wants where each sticker of a solved puzzle ends up, if that is the same
    /// wherever it may end up in a state that looks right.
    fn labels(&self) -> Option<[Colors; N_STICKERS]> {
        let mut labels = [None; N_STICKERS];
        for (p, pieces) in (0..).zip(&self.pieces()) {
            for (g, h) in choices(p, pieces) {
                for a in 0..4 {
                    let wanted = self.colors[sticker(p, a)];
                    if *labels[origin(g, h, p, a)].get_or_insert(wanted) != wanted {
                        return None;
                    }
                }
            }
        }
        // None at all if no state looks right.
        labels
            .iter()
            .all(Option::is_some)
            .then(|| labels.map(Option::unwrap))
    }

    pub(super) fn keys(&self) -> Option<Keys> {
        let labels = self.labels()?;
        let mut keys = Keys {
            state: vec![[0; BYTES]; N_POSITIONS],
            wanted: vec![[0; BYTES]; N_POSITIONS],
        };
        for p in 0..N_POSITIONS as u8 {
            for b in 0..BYTES as u8 {
                // The piece from `h` is at `p`, or a sequence moves what is at `h` there.
                let (g, h) = (piece_rotation(b, p), b & 15);
                for a in 0..4 {
                    let (from, to) = (origin(g, h, p, a), sticker(p, a));
                    let state = &mut keys.state[usize::from(p)][usize::from(b)];
                    *state = state.wrapping_add(sticker_hash(to, labels[from]));
                    let wanted = &mut keys.wanted[usize::from(p)][usize::from(b)];
                    *wanted = wanted.wrapping_add(sticker_hash(from, self.colors[to]) as u64);
                }
            }
        }
        Some(keys)
    }
}
