//! Goals that leave some of the puzzle open.
//!
//! A [`Goal`] says which colors each sticker may be, such as a painting with blanks: a
//! state meets it if, turned as a whole in some way, every sticker is one of its colors.

mod backward;
mod pieces;
#[cfg(test)]
mod tests;

use crate::geometry::{Face, N_POSITIONS, SignedPerm, position_index, position_vector};
use crate::oracle::Oracle;
use crate::stickers::{
    N_STICKERS, Painting, has_matching, home, piece_colors, sticker, sticker_side,
};

pub use backward::{BYTES, Backward, HoldSet, Keys};
pub use pieces::{Fillings, Towards};

use pieces::{NONE, Pieces, byte, homes, some_state, turn_to_fixed};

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
}
