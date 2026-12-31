//! Which pieces may be where, and the states that make.

use std::ops::ControlFlow;
use std::sync::LazyLock;

use rand::seq::SliceRandom;

use super::FIXED;
use crate::A4;
use crate::a4::MUL;
use crate::geometry::{N_POSITIONS, SignedPerm, position_frame, position_index, position_vector};
use crate::moves::rotation_twists;
use crate::oracle::{Oracle, orientation, orientation_rotation};
use crate::stickers::has_matching;

/// What may be where in the states that meet a goal, and those that meet another.
#[derive(Clone, Debug)]
pub struct Towards {
    pub(super) from: [Pieces; N_POSITIONS],
    pub(super) to: [Pieces; N_POSITIONS],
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
    pub(super) pieces: [Pieces; N_POSITIONS],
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

/// Pieces that may be at a position: by home, a bit for each orientation.
pub(super) type Pieces = [u16; N_POSITIONS];

pub(super) const NONE: Pieces = [0; N_POSITIONS];

pub(super) fn and(a: &Pieces, b: &Pieces) -> Pieces {
    std::array::from_fn(|h| a[h] & b[h])
}

/// The homes of the pieces that may be at each position.
pub(super) fn homes(pieces: &[Pieces; N_POSITIONS]) -> [u16; N_POSITIONS] {
    let mask = |p: &Pieces| (0..N_POSITIONS).fold(0, |m, h| m | u16::from(p[h] != 0) << h);
    pieces.each_ref().map(mask)
}

/// The byte of a piece that has byte `b` where it is, once it is moved as byte `way` says.
fn after(b: u8, way: u8) -> u8 {
    b & 15 | MUL[usize::from(way >> 4)][usize::from(b >> 4)] << 4
}

/// The pieces that may be where a move brings what is at another position, as byte `way`
/// says.
pub(super) fn brought(from: &[Pieces; N_POSITIONS], way: u8) -> Pieces {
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
pub(super) fn some_state(pieces: &[Pieces; N_POSITIONS]) -> Option<Oracle> {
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

/// What is at each position, as bytes of a [`Cube`](crate::Cube) (not normalized).
pub(super) fn bytes_of(state: &Oracle) -> [u8; N_POSITIONS] {
    let mut at = [0; N_POSITIONS];
    for h in 0..N_POSITIONS as u8 {
        let p = state.position_of(h);
        at[usize::from(p)] = byte(state.pieces[usize::from(h)], h, p);
    }
    at
}

/// The solved puzzle, turned as a whole.
pub(super) fn rotated(r: SignedPerm) -> Oracle {
    let mut state = Oracle::SOLVED;
    state.rotate(r);
    state
}

/// A rotation that brings position `p` to the fixed one.
pub(super) fn turn_to_fixed(p: u8) -> SignedPerm {
    let mut rotations = SignedPerm::rotations().iter();
    *rotations
        .find(|r| position_index(r.apply(position_vector(p))) == FIXED)
        .expect("rotations reach every position")
}

/// The byte of a [`Cube`](crate::Cube) for the piece with home `h` and rotation `g` at position `p`.
pub(super) fn byte(g: SignedPerm, h: u8, p: u8) -> u8 {
    h | orientation(g, h, p).index() << 4
}

/// The rotation of the piece that byte `b` puts at position `p`.
pub(super) fn rotation(b: u8, p: u8) -> SignedPerm {
    position_frame(p)
        .compose(orientation_rotation(
            A4::new(b >> 4).expect("an orientation"),
        ))
        .compose(position_frame(b & 15).inverse())
}
