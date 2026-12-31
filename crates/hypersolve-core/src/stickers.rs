//! Describing a state by its stickers, as painted from a real puzzle.
//!
//! The puzzle has 64 stickers: each of the 16 pieces shows four colors, one facing
//! out along each axis. Sticker `4p + a` is on the piece at position `p`, facing out
//! along axis `a` (on the cell [`sticker_side`]). A color is named by the cell it
//! belongs to when solved, so a [`Face`].
//!
//! - [`Puzzle::stickers`] and [`Puzzle::from_stickers`] convert between a puzzle
//!   and its colors, with errors that say what is wrong and where.
//! - [`deduce`] takes a partial painting and fills in every sticker whose color is
//!   forced by the rest: by its own piece, by which pieces are left, and by the
//!   parity and twist rules.

use std::fmt;

use crate::Cube;
use crate::geometry::{Axis, Face, N_POSITIONS, SignedPerm, position_name};
use crate::goal::{Goal, NONE, choices, homes, in_some_state};
use crate::puzzle::{Pose, Puzzle, piece_byte, piece_rotation};

pub const N_STICKERS: usize = 64;

/// The colors of all 64 stickers.
pub type Colors = [Face; N_STICKERS];

/// A partial painting: `None` for stickers not painted yet.
pub type Painting = [Option<Face>; N_STICKERS];

/// The sticker on position `p` facing out along `axis`.
pub const fn sticker(p: u8, axis: usize) -> usize {
    4 * p as usize + axis
}

/// The cell sticker `i` lies on.
pub fn sticker_side(i: usize) -> Face {
    Face::at(Axis::ALL[i % 4], (i / 4) as u8)
}

/// Where sticker `i` of a solved puzzle is in `state`.
pub fn place(state: &Puzzle, i: usize) -> usize {
    let g = state.piece((i / 4) as u8);
    let side = g.face(sticker_side(i));
    sticker(g.position((i / 4) as u8), side.axis().index())
}

/// The colors a piece with rotation `g` shows at position `p`, by axis: the color on
/// axis `a` is the home side that `g` turned to face out along `a`.
pub(crate) fn piece_colors(g: SignedPerm, p: u8) -> [Face; 4] {
    let inv = g.inverse();
    std::array::from_fn(|a| inv.face(sticker_side(sticker(p, a))))
}

/// The rotation of the piece that shows `colors` at position `p`, by axis, if there is one:
/// it turns the cell of each color to where that is seen.
fn piece_showing(colors: [Face; 4], p: u8) -> Option<SignedPerm> {
    let (mut perm, mut neg) = ([0; 4], 0);
    for (a, color) in colors.into_iter().enumerate() {
        let from = color.axis().index();
        perm[from] = a as u8;
        neg |= u8::from(color.sign() != sticker_side(sticker(p, a)).sign()) << from;
    }
    // Two colors of an axis leave another out.
    let axes = colors.iter().fold(0u8, |m, c| m | 1 << c.axis().index());
    let g = SignedPerm::new(perm, neg).filter(|_| axes == 0b1111)?;
    g.is_rotation().then_some(g)
}

/// The color of every sticker of a puzzle with this pose.
fn pose_colors(pose: &Pose) -> Colors {
    std::array::from_fn(|i| {
        let p = (i / 4) as u8;
        piece_rotation(pose[i / 4], p)
            .inverse()
            .face(sticker_side(i))
    })
}

/// Why stickers do not describe a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StickerError {
    /// A color is used more or fewer than 8 times.
    ColorCount { color: Face, count: usize },
    /// The colors on one piece are not those of any piece: two from opposite cells,
    /// or a mirror image of a real piece.
    ImpossiblePiece { position: u8 },
    /// Two positions hold the same piece.
    DuplicatePiece { positions: [u8; 2] },
    /// Two pieces are swapped (an odd permutation).
    SwappedPieces,
    /// A piece is twisted in place.
    TwistedPiece,
    /// No state matches a partial painting, for a reason spread over several pieces.
    NoState,
}

impl fmt::Display for StickerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StickerError::ColorCount { color, count } => write!(
                f,
                "{} is used {count} times; every color is used 8 times",
                color.symbol()
            ),
            StickerError::ImpossiblePiece { position } => write!(
                f,
                "the piece at {} has colors no piece has",
                position_name(*position)
            ),
            StickerError::DuplicatePiece { positions: [a, b] } => write!(
                f,
                "the pieces at {} and {} are the same piece",
                position_name(*a),
                position_name(*b)
            ),
            StickerError::SwappedPieces => {
                write!(f, "two pieces are swapped (no twists can do that)")
            }
            StickerError::TwistedPiece => {
                write!(f, "a piece is twisted in place (no twists can do that)")
            }
            StickerError::NoState => write!(f, "no state has these colors"),
        }
    }
}

impl std::error::Error for StickerError {}

impl StickerError {
    /// The positions to point at, if the error is about particular pieces.
    pub fn positions(&self) -> Vec<u8> {
        match self {
            StickerError::ImpossiblePiece { position } => vec![*position],
            StickerError::DuplicatePiece { positions } => positions.to_vec(),
            _ => Vec::new(),
        }
    }
}

impl Puzzle {
    /// The color of every sticker.
    pub fn stickers(&self) -> Colors {
        pose_colors(&self.pose())
    }

    /// The state with these colors, if a real puzzle can show them.
    pub fn from_stickers(colors: &Colors) -> Result<Puzzle, StickerError> {
        for color in Face::ALL {
            let count = colors.iter().filter(|&&c| c == color).count();
            if count != 8 {
                return Err(StickerError::ColorCount { color, count });
            }
        }
        let mut pose = [0; N_POSITIONS];
        let mut at = [None; N_POSITIONS];
        for p in 0..N_POSITIONS as u8 {
            let want: [Face; 4] = std::array::from_fn(|a| colors[sticker(p, a)]);
            let g = piece_showing(want, p).ok_or(StickerError::ImpossiblePiece { position: p })?;
            let h = g.inverse().position(p);
            if let Some(q) = at[h as usize] {
                return Err(StickerError::DuplicatePiece { positions: [q, p] });
            }
            at[h as usize] = Some(p);
            pose[usize::from(p)] = piece_byte(g, h, p);
        }
        let puzzle = Puzzle::from_pose(&pose);
        check(&puzzle.cube())?;
        Ok(puzzle)
    }
}

/// Whether twists can reach `cube` (whose pieces are all distinct).
fn check(cube: &Cube) -> Result<(), StickerError> {
    use crate::cube::InvalidCube;
    match cube.validate() {
        Ok(()) => Ok(()),
        Err(InvalidCube::OddPermutation) => Err(StickerError::SwappedPieces),
        Err(InvalidCube::TwistedOrientation) => Err(StickerError::TwistedPiece),
        Err(e) => unreachable!("a state of distinct rotated pieces: {e}"),
    }
}

/// What [`deduce`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deduction {
    /// The painting with every forced sticker filled in.
    pub colors: Painting,
    /// Why no state matches the painting, if none does.
    pub problem: Option<StickerError>,
}

/// Fills in every sticker whose color is forced by the painted ones.
pub fn deduce(painting: &Painting) -> Deduction {
    let mut out = Deduction {
        colors: *painting,
        problem: None,
    };
    // No color more than 8 times.
    for color in Face::ALL {
        let count = painting.iter().filter(|&&c| c == Some(color)).count();
        if count > 8 {
            out.problem = Some(StickerError::ColorCount { color, count });
            return out;
        }
    }
    let allowed = Goal::painted(painting).allowed();
    let homes = homes(&allowed);
    if let Some(p) = homes.iter().position(|&h| h == 0) {
        out.problem = Some(StickerError::ImpossiblePiece { position: p as u8 });
        return out;
    }
    // Two positions that can only hold the same one piece.
    for p in 0..N_POSITIONS {
        for q in p + 1..N_POSITIONS {
            if homes[p] == homes[q] && homes[p].count_ones() == 1 {
                out.problem = Some(StickerError::DuplicatePiece {
                    positions: [p as u8, q as u8],
                });
                return out;
            }
        }
    }

    let pieces = in_some_state(&allowed);
    if pieces[0] == NONE {
        out.problem = Some(match painting.iter().all(Option::is_some) {
            // A full painting: say exactly what is wrong.
            true => full_problem(painting),
            false => StickerError::NoState,
        });
        return out;
    }
    // The colors each sticker has in some matching state, as bit masks.
    let mut possible = [0u8; N_STICKERS];
    for (p, pieces) in (0..).zip(&pieces) {
        for (g, _) in choices(p, pieces) {
            for (a, f) in piece_colors(g, p).into_iter().enumerate() {
                possible[sticker(p, a)] |= 1 << f as u8;
            }
        }
    }
    for (i, c) in out.colors.iter_mut().enumerate() {
        if c.is_none() && possible[i].count_ones() == 1 {
            *c = Some(Face::ALL[possible[i].trailing_zeros() as usize]);
        }
    }
    out
}

fn full_problem(painting: &Painting) -> StickerError {
    let colors: Colors = std::array::from_fn(|i| painting[i].expect("full"));
    Puzzle::from_stickers(&colors)
        .err()
        .unwrap_or(StickerError::NoState)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::A4;
    use crate::cube::THEN_BYTE;
    use crate::twist::Twist;
    use std::time::{Duration, Instant};

    fn scrambled(n: usize, seed: usize) -> Puzzle {
        let cells = Face::ALL.into_iter().flat_map(Twist::all);
        let all: Vec<Twist> = cells.flat_map(|t| [t, t.whole()]).collect();
        let mut o = Puzzle::SOLVED;
        for i in 0..n {
            o.twist(all[(i * 37 + seed * 101 + 11) % all.len()]);
        }
        o
    }

    /// `o` with the piece at position 7 turned by a third in place.
    fn twisted_piece(o: &Puzzle) -> Pose {
        let third = (0..12).filter_map(A4::new).find(|a| a.c3() == 1).unwrap();
        let mut pose = o.pose();
        pose[7] = THEN_BYTE[usize::from(third.index())][usize::from(pose[7])];
        pose
    }

    fn painting(colors: &Colors) -> Painting {
        colors.map(Some)
    }

    #[test]
    fn solved_stickers_match_their_cells() {
        let s = Puzzle::SOLVED.stickers();
        for (i, &c) in s.iter().enumerate() {
            assert_eq!(c, sticker_side(i));
        }
    }

    #[test]
    fn stickers_round_trip() {
        for seed in 0..30 {
            let o = scrambled(25, seed);
            let colors = o.stickers();
            assert_eq!(Puzzle::from_stickers(&colors), Ok(o));
            for i in 0..N_STICKERS {
                assert_eq!(colors[place(&o, i)], sticker_side(i));
            }
        }
    }

    #[test]
    fn bad_paintings_say_what_is_wrong() {
        let o = scrambled(30, 3);
        let good = o.stickers();

        // Two stickers swapped on one piece: a mirror image.
        let mut c = good;
        c.swap(sticker(5, 0), sticker(5, 1));
        assert_eq!(
            Puzzle::from_stickers(&c),
            Err(StickerError::ImpossiblePiece { position: 5 })
        );

        // One sticker recolored: the counts are off.
        let mut c = good;
        c[sticker(2, 3)] = c[sticker(2, 3)].opposite();
        assert!(matches!(
            Puzzle::from_stickers(&c),
            Err(StickerError::ColorCount { .. })
        ));

        // One piece twisted in place, or two swapped.
        let twisted = pose_colors(&twisted_piece(&o));
        assert_eq!(
            Puzzle::from_stickers(&twisted),
            Err(StickerError::TwistedPiece)
        );
        let mut pose = o.pose();
        pose.swap(3, 9);
        assert_eq!(
            Puzzle::from_stickers(&pose_colors(&pose)),
            Err(StickerError::SwappedPieces)
        );
    }

    #[test]
    fn deduction_fills_in_forced_stickers() {
        for seed in 0..10 {
            let o = scrambled(30, seed);
            let good = o.stickers();

            // Nothing painted: nothing forced.
            let d = deduce(&[None; N_STICKERS]);
            assert!(d.problem.is_none() && d.colors.iter().all(Option::is_none));

            // One sticker missing from each of several pieces: each is forced by
            // the other three on its piece.
            let mut p = painting(&good);
            for q in 0..8u8 {
                p[sticker(q * 2, (q % 4) as usize)] = None;
            }
            let d = deduce(&p);
            assert_eq!(d.colors, painting(&good), "seed {seed}");

            // The last piece with one sticker painted: on its own a piece needs
            // three, but which piece is left and the twist rule force the rest.
            let mut p = painting(&good);
            for a in 1..4 {
                p[sticker(6, a)] = None;
            }
            let d = deduce(&p);
            assert_eq!((d.colors, d.problem), (painting(&good), None));

            // The last piece blank: the rules leave it four orientations, so its
            // stickers stay blank, but nothing else is disturbed.
            let mut p = painting(&good);
            for a in 0..4 {
                p[sticker(6, a)] = None;
            }
            let d = deduce(&p);
            assert_eq!(d.colors, p);
            assert!(d.problem.is_none());

            // A full, valid painting is unchanged.
            assert_eq!(deduce(&painting(&good)).colors, painting(&good));
        }
    }

    #[test]
    fn deduction_never_guesses() {
        // With many pieces open, every filled-in sticker is right for the real state.
        for seed in 0..5 {
            let o = scrambled(30, seed);
            let good = o.stickers();
            let mut p = painting(&good);
            for i in (0..N_STICKERS).filter(|i| (i * 7 + seed) % 3 != 0) {
                p[i] = None;
            }
            let d = deduce(&p);
            assert!(d.problem.is_none());
            for (i, (c, g)) in d.colors.iter().zip(good).enumerate() {
                if let Some(c) = c {
                    assert_eq!(*c, g, "sticker {i}");
                }
            }
        }
    }

    #[test]
    fn too_many_of_a_color_is_caught_at_once() {
        // Nine R stickers, each on its own piece: only eight pieces have R.
        let mut p = [None; N_STICKERS];
        for q in 0..9u8 {
            p[sticker(q, (q % 4) as usize)] = Some(Face::R);
        }
        let start = Instant::now();
        let d = deduce(&p);
        assert_eq!(
            d.problem,
            Some(StickerError::ColorCount {
                color: Face::R,
                count: 9
            })
        );
        assert!(start.elapsed() < Duration::from_millis(5));
    }

    #[test]
    fn hidden_contradictions_are_found_quickly() {
        // A piece with both R and L can't exist.
        let mut p = [None; N_STICKERS];
        p[sticker(0, 0)] = Some(Face::R);
        p[sticker(0, 1)] = Some(Face::L);
        assert_eq!(
            deduce(&p).problem,
            Some(StickerError::ImpossiblePiece { position: 0 })
        );
        // Five positions that must all hold one of four pieces: the four with both
        // R and U (RUFI, RUFO, RUBI, RUBO). Painting R and U on five pieces leaves
        // no way to give each its own.
        let mut p = [None; N_STICKERS];
        for q in 0..5u8 {
            p[sticker(q, 0)] = Some(Face::R);
            p[sticker(q, 1)] = Some(Face::U);
        }
        let start = Instant::now();
        let d = deduce(&p);
        assert!(d.problem.is_some(), "{d:?}");
        assert!(
            start.elapsed() < Duration::from_millis(20),
            "{:?}",
            start.elapsed()
        );
    }

    /// Random paintings (mostly impossible ones) don't take long, and anything filled in agrees with what was painted.
    #[test]
    fn random_paintings_stay_fast() {
        let mut x = 12345u64;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        let mut worst = Duration::ZERO;
        for _ in 0..200 {
            let mut p = [None; N_STICKERS];
            for _ in 0..next(40) {
                p[next(64) as usize] = Some(Face::ALL[next(8) as usize]);
            }
            let start = Instant::now();
            let d = deduce(&p);
            worst = worst.max(start.elapsed());
            for (painted, deduced) in p.iter().zip(&d.colors) {
                if painted.is_some() {
                    assert_eq!(deduced, painted);
                }
            }
        }
        assert!(worst < Duration::from_millis(120), "{worst:?}");
    }

    #[test]
    fn deduction_finds_contradictions() {
        let good = scrambled(30, 1).stickers();
        // Two positions painted as the same piece.
        let mut p = [None; N_STICKERS];
        for a in 0..4 {
            p[sticker(0, a)] = Some(good[sticker(4, a)]);
            p[sticker(4, a)] = Some(good[sticker(4, a)]);
        }
        // (Position 0 and 4 differ in z, so copying colors may make position 0
        // impossible instead; either is a contradiction.)
        assert!(deduce(&p).problem.is_some());
        // A twisted piece, with everything painted.
        let o = scrambled(30, 2);
        assert_eq!(
            deduce(&painting(&pose_colors(&twisted_piece(&o)))).problem,
            Some(StickerError::TwistedPiece)
        );
    }
}
