//! Goals that leave some of the puzzle open.
//!
//! A [`Goal`] says which colors each sticker may be, such as a painting with blanks: a
//! state meets it if, turned as a whole in some way, every sticker is one of its colors.

use std::sync::LazyLock;

mod backward;
mod pieces;
#[cfg(test)]
mod tests;

use crate::geometry::{Face, N_POSITIONS, SignedPerm};
use crate::puzzle::{Puzzle, piece_rotation};
use crate::stickers::{N_STICKERS, Painting, piece_colors, sticker, sticker_side};

pub use backward::{BYTES, Backward, Held, HoldSet, Keys};
pub use pieces::{Fillings, Towards};

use pieces::{EVERY, Pieces, and, or, some_state};
pub(crate) use pieces::{NONE, choices, homes, in_some_state};

/// The position that the solver's moves don't touch.
const FIXED: u8 = 15;

/// What the puzzle should look like where it matters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    colors: [Colors; N_STICKERS],
}

/// A set of colors: bit `i` for [`Face`] number `i`.
pub type Colors = u8;

const ANY: Colors = Colors::MAX;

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
    pub fn shows(&self, state: &Puzzle) -> bool {
        self.shows_turned(&state.pieces(), SignedPerm::IDENTITY)
    }

    /// Whether a puzzle of these [`Puzzle::pieces`] looks right once it is rotated by `r`.
    fn shows_turned(&self, pieces: &[SignedPerm; N_POSITIONS], r: SignedPerm) -> bool {
        (0..N_POSITIONS as u8).all(|h| {
            let g = r.compose(pieces[usize::from(h)]);
            let p = g.position(h);
            self.takes(p, &piece_colors(g, p))
        })
    }

    /// Whether a piece showing `colors` looks right at position `p`.
    fn takes(&self, p: u8, colors: &[Face; 4]) -> bool {
        (0..4).all(|a| self.colors[sticker(p, a)] >> colors[a] as u8 & 1 == 1)
    }

    /// The rotations of the whole puzzle after which `state` looks right.
    pub fn rotations(&self, state: &Puzzle) -> impl Iterator<Item = SignedPerm> {
        let pieces = state.pieces();
        // Each puts one of the pieces there at the position that takes the fewest.
        let anchor = self.anchor();
        let holds = choices(anchor, &self.allowed_at(anchor))
            .map(move |(g, h)| g.compose(pieces[usize::from(h)].inverse()));
        holds.filter(move |&r| self.shows_turned(&pieces, r))
    }

    /// Whether `state` meets the goal, turned as a whole in some way.
    pub fn is_met(&self, state: &Puzzle) -> bool {
        self.rotations(state).next().is_some()
    }

    /// The states that look right, for picking some at random.
    pub fn fillings(&self) -> Fillings {
        Fillings {
            pieces: self.pieces(),
        }
    }

    /// A state that looks right, filling in at random what is open, if there is one.
    pub fn random_state<R: rand::Rng + ?Sized>(&self, rng: &mut R) -> Option<Puzzle> {
        self.fillings().random(rng)
    }

    /// A state that meets this goal, if every other one is as good for getting to `to`, since
    /// all that `to` is about is painted.
    pub fn stand_in(&self, to: &Goal) -> Option<Puzzle> {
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

    /// The pieces each position holds in the states that look right.
    fn pieces(&self) -> [Pieces; N_POSITIONS] {
        in_some_state(&self.allowed())
    }

    /// The pieces each position may hold, whatever is at the others.
    pub(crate) fn allowed(&self) -> [Pieces; N_POSITIONS] {
        std::array::from_fn(|p| self.allowed_at(p as u8))
    }

    /// The pieces position `p` may hold.
    fn allowed_at(&self, p: u8) -> Pieces {
        /// The pieces that show each color on each sticker.
        static SHOWING: LazyLock<[[Pieces; 8]; N_STICKERS]> = LazyLock::new(|| {
            let mut showing = [[NONE; 8]; N_STICKERS];
            for (p, b) in (0..N_POSITIONS as u8).flat_map(|p| (0..BYTES as u8).map(move |b| (p, b)))
            {
                for (a, f) in piece_colors(piece_rotation(b, p), p)
                    .into_iter()
                    .enumerate()
                {
                    showing[sticker(p, a)][f as usize][usize::from(b & 15)] |= 1 << (b >> 4);
                }
            }
            showing
        });
        (0..4).map(|a| sticker(p, a)).fold(EVERY, |pieces, i| {
            let colors = (0..8).filter(|f| self.colors[i] >> f & 1 == 1);
            and(&pieces, &colors.fold(NONE, |s, f| or(&s, &SHOWING[i][f])))
        })
    }

    /// The goal seen through rotation `r`: states conjugated by it meet it when they met
    /// this one.
    fn turned(&self, r: SignedPerm) -> Goal {
        let mut colors = [ANY; N_STICKERS];
        for (i, &may) in self.colors.iter().enumerate() {
            let p = r.position((i / 4) as u8);
            let side = r.face(sticker_side(i));
            if may != ANY {
                colors[sticker(p, side.axis().index())] = Face::ALL
                    .into_iter()
                    .filter(|&f| may >> f as u8 & 1 == 1)
                    .fold(0, |c, f| c | 1 << r.face(f) as u8);
            }
        }
        Goal { colors }
    }

    /// The position that may hold the fewest pieces.
    fn anchor(&self) -> u8 {
        let count = |p| {
            self.allowed_at(p)
                .iter()
                .map(|o| o.count_ones())
                .sum::<u32>()
        };
        (0..N_POSITIONS as u8)
            .min_by_key(|&p| count(p))
            .expect("positions")
    }
}
