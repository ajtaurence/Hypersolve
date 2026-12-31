//! Twists of the puzzle: any cell turned in any way, or the whole puzzle.
//!
//! A cell is a cube, so there are 23 ways to turn it. A [`Twist`] is a cell and one of
//! them, by number, and says what happens to the puzzle: equal twists are equal, and
//! there are no others. A [`Handle`] is what a twist is written or clicked with, and there
//! can be several for the same twist: `RUF` and `RDB` are one half turn.

use crate::geometry::{Axis, Face, SignedPerm, Vec4};

/// Ways to turn a cell.
pub const N_TURNS: usize = 23;

/// The handle of each way to turn a cell, along its [`local_axes`], and how often it is
/// turned: quarter turns, half turns about edges, third turns about corners, then half turns
/// about faces. Move indices, and so saved tables, depend on the order.
const TURNS: [([i8; 3], u8); N_TURNS] = [
    ([1, 0, 0], 1),
    ([0, 1, 0], 1),
    ([0, 0, 1], 1),
    ([0, 0, -1], 1),
    ([0, -1, 0], 1),
    ([-1, 0, 0], 1),
    ([1, 1, 0], 1),
    ([1, 0, 1], 1),
    ([1, 0, -1], 1),
    ([1, -1, 0], 1),
    ([0, 1, 1], 1),
    ([0, 1, -1], 1),
    ([1, 1, 1], 1),
    ([1, 1, -1], 1),
    ([1, -1, 1], 1),
    ([1, -1, -1], 1),
    ([-1, 1, 1], 1),
    ([-1, 1, -1], 1),
    ([-1, -1, 1], 1),
    ([-1, -1, -1], 1),
    ([1, 0, 0], 2),
    ([0, 1, 0], 2),
    ([0, 0, 1], 2),
];

/// The first half turn about a face.
const FACE_HALVES: u8 = 20;

/// No turn, in tables.
const NONE: u8 = u8::MAX;

/// The number of a direction in [`TURN_ABOUT`].
const fn direction_index(d: [i8; 3]) -> usize {
    (9 * (d[0] + 1) + 3 * (d[1] + 1) + d[2] + 1) as usize
}

const fn opposite(d: [i8; 3]) -> [i8; 3] {
    [-d[0], -d[1], -d[2]]
}

/// The clockwise turn about each direction. Those about opposite edges are the same.
const TURN_ABOUT: [u8; 27] = {
    let mut turns = [NONE; 27];
    let mut i = 0;
    while i < FACE_HALVES {
        let d = TURNS[i as usize].0;
        turns[direction_index(d)] = i;
        if order(d) == 2 {
            turns[direction_index(opposite(d))] = i;
        }
        i += 1;
    }
    turns
};

const INVERSE: [u8; N_TURNS] = {
    let mut inverse = [0; N_TURNS];
    let mut i = 0;
    while i < N_TURNS {
        inverse[i] = match TURNS[i] {
            (d, 1) => TURN_ABOUT[direction_index(opposite(d))],
            _ => i as u8,
        };
        i += 1;
    }
    inverse
};

/// How many turns about a direction make a whole one: 4 for a face, 2 for an edge and 3 for a
/// corner.
const fn order(d: [i8; 3]) -> u8 {
    [0, 4, 2, 3][(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as usize]
}

/// The axes of a cell, in the order that its neighbors are written: y, z, x, w without its
/// own.
const fn local_axes(cell: Face) -> [usize; 3] {
    match cell.axis() {
        Axis::X => [1, 2, 3],
        Axis::Y => [2, 0, 3],
        Axis::Z => [1, 0, 3],
        Axis::W => [1, 2, 0],
    }
}

/// The rotation of the puzzle that turns a cell `times` clockwise about `d`.
///
/// Clockwise is as seen from outside, in the cell's space oriented so that `(b1, b2, b3)` is
/// right-handed when `det(b1, b2, b3, n) = -1` for its normal `n`. This is the convention of
/// hypercubing.xyz: `RU` turns O to F.
const fn rotation(cell: Face, d: [i8; 3], times: u8) -> SignedPerm {
    let axes = local_axes(cell);
    // Whether the local axes are right-handed.
    let hand = match cell.axis() {
        Axis::X | Axis::Y => cell.sign(),
        Axis::Z | Axis::W => -cell.sign(),
    };
    let mut perm = [0, 1, 2, 3];
    let mut neg = 0;
    let mut i = 0;
    while i < 3 {
        let mut j = 0;
        while j < 3 {
            // Component `j` of where unit vector `i` goes, by Rodrigues' formula.
            let along = d[i] * d[j];
            let itself = (i == j) as i8;
            let across = match (3 + j - i) % 3 {
                1 => hand * d[3 - i - j],
                2 => -hand * d[3 - i - j],
                _ => 0,
            };
            let x = match (order(d), times) {
                (4, 1) => along - across,
                (4, _) => 2 * along - itself,
                (2, _) => along - itself,
                _ => (along - itself - across) / 2,
            };
            if x != 0 {
                perm[axes[i]] = axes[j] as u8;
                neg |= ((x < 0) as u8) << axes[i];
            }
            j += 1;
        }
        i += 1;
    }
    SignedPerm::new(perm, neg).expect("a permutation")
}

/// The rotation of each turn of each cell.
static ROTATIONS: [[SignedPerm; N_TURNS]; 8] = {
    let mut rotations = [[SignedPerm::IDENTITY; N_TURNS]; 8];
    let mut i = 0;
    while i < 8 * N_TURNS {
        let (cell, turn) = (i / N_TURNS, i % N_TURNS);
        let (d, times) = TURNS[turn];
        rotations[cell][turn] = rotation(Face::ALL[cell], d, times);
        i += 1;
    }
    rotations
};

/// The turn of each cell that is a rotation, by its index.
static TURN_BY: [[u8; 384]; 8] = {
    let mut turns = [[NONE; 384]; 8];
    let mut i = 0;
    while i < 8 * N_TURNS {
        let (cell, turn) = (i / N_TURNS, i % N_TURNS);
        turns[cell][ROTATIONS[cell][turn].index()] = turn as u8;
        i += 1;
    }
    turns
};

/// Where a cell is taken hold of to twist it: the middle of one of its faces, edges or
/// corners.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Handle {
    cell: Face,
    /// Along its [`local_axes`]: -1, 0 or 1, but not all 0.
    toward: [i8; 3],
}

impl Handle {
    /// The handle of `cell` towards one, two or three of its neighbors, as the sum of their
    /// normals. `None` if `dir` isn't one.
    pub fn new(cell: Face, dir: Vec4) -> Option<Handle> {
        let toward = local_axes(cell).map(|a| dir[a]);
        let valid = dir[cell.axis().index()] == 0
            && dir.iter().all(|x| (-1..=1).contains(x))
            && toward != [0; 3];
        valid.then_some(Handle { cell, toward })
    }

    /// The 26 handles of `cell`.
    pub fn all(cell: Face) -> impl Iterator<Item = Handle> {
        let each = |i: i8| [i / 9, i / 3 % 3, i % 3].map(|x| x - 1);
        let directions = (0..27).map(each).filter(|&d| d != [0; 3]);
        directions.map(move |toward| Handle { cell, toward })
    }

    pub fn cell(self) -> Face {
        self.cell
    }

    /// The neighbors it is towards, in the order they are written.
    pub fn neighbors(self) -> impl Iterator<Item = Face> {
        let axes = local_axes(self.cell).into_iter().zip(self.toward);
        axes.filter(|&(_, x)| x != 0)
            .map(|(a, x)| Face::from_axis(Axis::ALL[a], x > 0))
    }

    /// The sum of the normals of its neighbors.
    pub fn dir(self) -> Vec4 {
        let mut dir = [0; 4];
        for (a, x) in local_axes(self.cell).into_iter().zip(self.toward) {
            dir[a] = x;
        }
        dir
    }

    /// How many twists about it do nothing: 4 for a face, 2 for an edge and 3 for a corner.
    pub fn order(self) -> u8 {
        order(self.toward)
    }

    /// Twists `times` clockwise as seen from outside, or back if negative. `None` if that does
    /// nothing.
    pub fn twist(self, times: i8) -> Option<Twist> {
        let order = self.order() as i8;
        let turn = match times.rem_euclid(order) {
            0 => return None,
            1 => TURN_ABOUT[direction_index(self.toward)],
            2 if order == 4 => {
                let axis = self.toward.iter().position(|&x| x != 0);
                FACE_HALVES + axis.expect("a face") as u8
            }
            _ => TURN_ABOUT[direction_index(opposite(self.toward))],
        };
        Some(Twist {
            cell: self.cell,
            turn,
            whole: false,
        })
    }
}

/// A twist of one cell, or a rotation of the whole puzzle that keeps some cell in place.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Twist {
    /// If it is the whole puzzle, the first of R, U, F and O that stays in place.
    cell: Face,
    /// Of [`TURNS`].
    turn: u8,
    whole: bool,
}

impl Twist {
    /// The twist of `cell` with number `turn`, below [`N_TURNS`].
    pub(crate) const fn numbered(cell: Face, turn: u8) -> Twist {
        assert!((turn as usize) < N_TURNS);
        let whole = false;
        Twist { cell, turn, whole }
    }

    /// The twists of `cell`.
    pub fn all(cell: Face) -> impl ExactSizeIterator<Item = Twist> + Clone {
        (0..N_TURNS as u8).map(move |turn| Twist::numbered(cell, turn))
    }

    /// The twist of `cell` that turns it by `rotation`, if there is one.
    pub fn of_cell(cell: Face, rotation: SignedPerm) -> Option<Twist> {
        let turn = TURN_BY[cell as usize][rotation.index()];
        (turn != NONE).then(|| Twist::numbered(cell, turn))
    }

    /// The whole puzzle turned by `rotation`. `None` if that does nothing, or keeps no cell in
    /// place ([`rotation_twists`](crate::moves::rotation_twists) makes those of two).
    pub fn of_puzzle(rotation: SignedPerm) -> Option<Twist> {
        let cells = [Face::R, Face::U, Face::F, Face::O].into_iter();
        let mut twists = cells.filter_map(|cell| Twist::of_cell(cell, rotation));
        twists.next().map(|t| Twist { whole: true, ..t })
    }

    /// The whole puzzle turned as this turns its cell.
    pub fn whole(self) -> Twist {
        Twist::of_puzzle(self.rotation()).expect("it keeps its cell")
    }

    /// The opposite cell turned as this turns its cell. (Seen from there, it is the other way.)
    /// The whole puzzle turned is the same from both.
    pub fn across(self) -> Twist {
        if self.is_rotation() {
            return self;
        }
        Twist {
            cell: self.cell.opposite(),
            ..self.inverse()
        }
    }

    /// The cell it turns or, for a rotation of the whole puzzle, one that stays in place.
    pub const fn face(self) -> Face {
        self.cell
    }

    pub(crate) const fn number(self) -> u8 {
        self.turn
    }

    /// Whether it turns the whole puzzle.
    pub const fn is_rotation(self) -> bool {
        self.whole
    }

    /// What it does to the pieces that it moves.
    pub const fn rotation(self) -> SignedPerm {
        ROTATIONS[self.cell as usize][self.turn as usize]
    }

    /// The handle to write it with, and how many times it is turned: once, or twice for a half
    /// turn about a face.
    pub const fn handle(self) -> (Handle, u8) {
        let (toward, times) = TURNS[self.turn as usize];
        let cell = self.cell;
        (Handle { cell, toward }, times)
    }

    /// How many times it has to be done to do nothing.
    pub const fn order(self) -> u8 {
        let (toward, times) = TURNS[self.turn as usize];
        order(toward) / times
    }

    /// The twist `s ∘ self ∘ s⁻¹`: the same twist seen through symmetry `s` (which
    /// may be a reflection, turning clockwise twists anticlockwise).
    pub fn conjugated(self, s: SignedPerm) -> Twist {
        let rotation = s.compose(self.rotation()).compose(s.inverse());
        let twist = match self.whole {
            true => Twist::of_puzzle(rotation),
            false => Twist::of_cell(s.face(self.cell), rotation),
        };
        twist.expect("it keeps the cell")
    }

    pub const fn inverse(self) -> Twist {
        Twist {
            cell: self.cell,
            turn: INVERSE[self.turn as usize],
            whole: self.whole,
        }
    }

    /// Whether it moves the piece at position `p`.
    pub const fn affects(self, p: u8) -> bool {
        self.whole || self.cell.holds(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_cell_turns_as_a_cube() {
        for cell in Face::ALL {
            for h in Handle::all(cell) {
                let r = h.twist(1).unwrap().rotation();
                assert!(r.is_rotation());
                assert_eq!(r.face(cell), cell);
                assert_eq!(r.apply(h.dir()), h.dir());
                // Turning on is turning by the rotation again.
                let mut total = SignedPerm::IDENTITY;
                for n in 0..5 {
                    let twist = h.twist(n);
                    assert_eq!(twist.is_none(), total == SignedPerm::IDENTITY);
                    assert_eq!(twist, Twist::of_cell(cell, total));
                    assert_eq!(h.twist(-n), twist.map(|t| t.inverse()));
                    total = r.compose(total);
                }
            }
            let rotations: HashSet<_> = Twist::all(cell).map(Twist::rotation).collect();
            assert_eq!(rotations.len(), N_TURNS);
        }
    }

    #[test]
    fn twists_have_one_value() {
        let mut all = HashSet::new();
        for t in Face::ALL.into_iter().flat_map(Twist::all) {
            let (handle, times) = t.handle();
            assert_eq!(handle.twist(times as i8), Some(t));
            assert_eq!(t.across().rotation(), t.rotation());
            assert_eq!(t.inverse().rotation(), t.rotation().inverse());
            assert_eq!(t.order(), t.rotation().order());
            assert_eq!(t.whole(), t.across().whole());
            assert_eq!(t.whole().rotation(), t.rotation());
            assert_eq!(t.whole().across(), t.whole());
            all.extend([t, t.whole()]);
        }
        let rotations: HashSet<_> = all.iter().filter(|t| t.is_rotation()).collect();
        let distinct: HashSet<_> = rotations.iter().map(|t| t.rotation()).collect();
        assert_eq!((all.len(), distinct.len()), (8 * 23 + 74, rotations.len()));
        assert!(Twist::of_puzzle(SignedPerm::IDENTITY).is_none());
        let turn = SignedPerm::quarter_turn(Face::R, Face::U);
        assert!(Twist::of_cell(Face::U, turn).is_none());
        let both = turn.compose(SignedPerm::quarter_turn(Face::F, Face::O));
        assert!(Twist::of_puzzle(both).is_none());
    }

    /// `RU` turns O to F, the convention of hypercubing.xyz.
    #[test]
    fn twists_turn_clockwise() {
        let twist = |cell: Face, toward: &[Face]| {
            let add = |v: Vec4, f: &Face| std::array::from_fn(|i| v[i] + f.vector()[i]);
            let handle = Handle::new(cell, toward.iter().fold([0; 4], add));
            handle.unwrap().twist(1).unwrap().rotation()
        };
        use Face::*;
        let (ru, ro) = (twist(R, &[U]), twist(R, &[O]));
        assert_eq!((ru.face(O), ru.face(F)), (F, I));
        assert_eq!(twist(O, &[U]).face(F), R);
        // About a corner and an edge as made of quarter turns.
        assert_eq!(twist(R, &[U, F, O]), ru.compose(ro));
        assert_eq!(twist(R, &[U, F]), ru.compose(ru).compose(ro));
    }

    #[test]
    fn handles_are_on_their_cell() {
        assert!(Handle::new(Face::R, [0; 4]).is_none());
        assert!(Handle::new(Face::R, [1, 1, 0, 0]).is_none());
        assert!(Handle::new(Face::R, [0, 2, 0, 0]).is_none());
        for h in Face::ALL.into_iter().flat_map(Handle::all) {
            assert_eq!(Handle::new(h.cell(), h.dir()), Some(h));
        }
    }
}
