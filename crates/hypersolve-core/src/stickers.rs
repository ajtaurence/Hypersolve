//! Describing a state by its stickers, as painted from a real puzzle.
//!
//! The puzzle has 64 stickers: each of the 16 pieces shows four colors, one facing
//! out along each axis. Sticker `4p + a` is on the piece at position `p`, facing out
//! along axis `a` (on the cell [`sticker_side`]). A color is named by the cell it
//! belongs to when solved, so a [`Face`].
//!
//! - [`Oracle::stickers`] and [`Oracle::from_stickers`] convert between a physical
//!   state and its colors, with errors that say what is wrong and where.
//! - [`deduce`] takes a partial painting and fills in every sticker whose color is
//!   forced by the rest: by its own piece, by which pieces are left, and by the
//!   parity and twist rules.

use std::fmt;
use std::time::{Duration, Instant};

use crate::geometry::{
    Axis, Face, N_POSITIONS, SignedPerm, position_index, position_name, position_vector,
};
use crate::oracle::Oracle;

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
    let (p, a) = ((i / 4) as u8, i % 4);
    Face::from_axis(Axis::ALL[a], position_vector(p)[a] > 0)
}

/// Where sticker `i` of a solved puzzle is in `state`.
pub fn place(state: &Oracle, i: usize) -> usize {
    let g = state.pieces[i / 4];
    let side = Face::from_vector(g.apply(sticker_side(i).vector())).expect("a cell");
    let p = position_index(g.apply(position_vector((i / 4) as u8)));
    sticker(p, side.axis().index())
}

/// The colors a piece with rotation `g` shows at position `p`, by axis: the color on
/// axis `a` is the home side that `g` turned to face out along `a`.
pub(crate) fn piece_colors(g: SignedPerm, p: u8) -> [Face; 4] {
    let inv = g.inverse();
    std::array::from_fn(|a| {
        Face::from_vector(inv.apply(sticker_side(sticker(p, a)).vector()))
            .expect("a signed permutation maps faces to faces")
    })
}

/// The home position of the piece with rotation `g` at position `p`.
pub(crate) fn home(g: SignedPerm, p: u8) -> u8 {
    position_index(g.inverse().apply(position_vector(p)))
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

impl Oracle {
    /// The color of every sticker.
    pub fn stickers(&self) -> Colors {
        let mut out = [Face::R; N_STICKERS];
        for h in 0..N_POSITIONS as u8 {
            let g = self.pieces[h as usize];
            let p = self.position_of(h);
            for (a, c) in piece_colors(g, p).into_iter().enumerate() {
                out[sticker(p, a)] = c;
            }
        }
        out
    }

    /// The state with these colors, if a real puzzle can show them.
    pub fn from_stickers(colors: &Colors) -> Result<Oracle, StickerError> {
        for color in Face::ALL {
            let count = colors.iter().filter(|&&c| c == color).count();
            if count != 8 {
                return Err(StickerError::ColorCount { color, count });
            }
        }
        let mut o = Oracle::SOLVED;
        let mut at = [None; N_POSITIONS];
        for p in 0..N_POSITIONS as u8 {
            let want: [Face; 4] = std::array::from_fn(|a| colors[sticker(p, a)]);
            let g = *SignedPerm::rotations()
                .iter()
                .find(|&&g| piece_colors(g, p) == want)
                .ok_or(StickerError::ImpossiblePiece { position: p })?;
            let h = home(g, p);
            if let Some(q) = at[h as usize] {
                return Err(StickerError::DuplicatePiece { positions: [q, p] });
            }
            at[h as usize] = Some(p);
            o.pieces[h as usize] = g;
        }
        check(&o)?;
        Ok(o)
    }
}

/// Whether twists can reach `o` (whose pieces are all distinct).
fn check(o: &Oracle) -> Result<(), StickerError> {
    use crate::cube::InvalidCube;
    match o.to_cube().validate() {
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
    /// Whether the search finished everywhere. If not (it gave up on some very
    /// open cases), a few forced stickers may have been left blank; nothing filled in
    /// is ever wrong.
    pub exact: bool,
}

/// A piece choice at a position: its rotation and its home.
pub(crate) type Choice = (SignedPerm, u8);

/// The rotations each position could hold each piece in: `[position][home]`.
pub(crate) type ByHome = [[Vec<SignedPerm>; N_POSITIONS]; N_POSITIONS];

/// Whether every open position can get its own piece: a perfect matching between
/// positions and the pieces each could hold (`masks`), by augmenting paths.
pub(crate) fn has_matching(masks: &[u16]) -> bool {
    fn augment(p: usize, masks: &[u16], seen: &mut u16, owner: &mut [Option<usize>; 16]) -> bool {
        let mut m = masks[p] & !*seen;
        while m != 0 {
            let h = m.trailing_zeros() as usize;
            m &= m - 1;
            *seen |= 1 << h;
            if owner[h].is_none_or(|q| augment(q, masks, seen, owner)) {
                owner[h] = Some(p);
                return true;
            }
        }
        false
    }
    let mut owner = [None; 16];
    (0..masks.len()).all(|p| augment(p, masks, &mut 0, &mut owner))
}

/// Searches for a state agreeing with the candidates, with distinct pieces that
/// twists can reach.
pub(crate) struct Search<'a> {
    by_home: &'a ByHome,
    /// Which pieces to try first.
    pub(crate) order: [u8; N_POSITIONS],
    /// The pieces each position could hold.
    homes: [u16; N_POSITIONS],
    pub(crate) chosen: [Option<Choice>; N_POSITIONS],
    used: u16,
    nodes: usize,
    deadline: Instant,
}

impl Search<'_> {
    pub(crate) fn new(by_home: &ByHome, deadline: Instant) -> Search<'_> {
        Search {
            by_home,
            order: std::array::from_fn(|i| i as u8),
            homes: std::array::from_fn(|p| {
                (0..16)
                    .filter(|&h| !by_home[p][h].is_empty())
                    .fold(0, |m, h| m | 1 << h)
            }),
            chosen: [None; N_POSITIONS],
            used: 0,
            nodes: 0,
            deadline,
        }
    }

    fn choose(&mut self, p: usize, c: Choice) {
        self.chosen[p] = Some(c);
        self.used |= 1 << c.1;
    }

    fn unchoose(&mut self, p: usize) {
        if let Some((_, h)) = self.chosen[p].take() {
            self.used &= !(1 << h);
        }
    }

    /// `Some(true)` with `chosen` complete if a state exists, `Some(false)` if none
    /// does, `None` if time ran out.
    pub(crate) fn run(&mut self) -> Option<bool> {
        self.nodes += 1;
        if self.nodes.is_multiple_of(64) && Instant::now() > self.deadline {
            return None;
        }
        let open: Vec<usize> = (0..N_POSITIONS)
            .filter(|&p| self.chosen[p].is_none())
            .collect();
        if open.is_empty() {
            let mut o = Oracle::SOLVED;
            for c in self.chosen.iter().flatten() {
                o.pieces[c.1 as usize] = c.0;
            }
            return Some(check(&o).is_ok());
        }
        let masks: Vec<u16> = open.iter().map(|&p| self.homes[p] & !self.used).collect();
        if !has_matching(&masks) {
            return Some(false);
        }
        // The open position with the fewest choices left.
        let options = |i: usize| {
            let (p, mut m, mut n) = (open[i], masks[i], 0);
            while m != 0 {
                n += self.by_home[p][m.trailing_zeros() as usize].len();
                m &= m - 1;
            }
            n
        };
        let i = (0..open.len()).min_by_key(|&i| options(i)).expect("open");
        let (p, m) = (open[i], masks[i]);
        for h in self.order {
            if m >> h & 1 == 0 {
                continue;
            }
            for k in 0..self.by_home[p][h as usize].len() {
                let g = self.by_home[p][h as usize][k];
                self.choose(p, (g, h));
                match self.run() {
                    Some(false) => self.unchoose(p),
                    Some(true) => return Some(true),
                    None => {
                        self.unchoose(p);
                        return None;
                    }
                }
            }
        }
        Some(false)
    }
}

/// How long [`deduce`] may search. Real paintings take a few milliseconds; this
/// keeps contrived ones from stalling a UI (some forced colors are then left blank).
const TIME_LIMIT: Duration = Duration::from_millis(40);

/// Fills in every sticker whose color is forced by the painted ones.
pub fn deduce(painting: &Painting) -> Deduction {
    let deadline = Instant::now() + TIME_LIMIT;
    let mut out = Deduction {
        colors: *painting,
        problem: None,
        exact: true,
    };
    // No color more than 8 times.
    for color in Face::ALL {
        let count = painting.iter().filter(|&&c| c == Some(color)).count();
        if count > 8 {
            out.problem = Some(StickerError::ColorCount { color, count });
            return out;
        }
    }
    // The pieces each position could hold, given its own painted stickers.
    let mut by_home: ByHome = std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()));
    for p in 0..N_POSITIONS as u8 {
        for &g in SignedPerm::rotations() {
            let colors = piece_colors(g, p);
            if (0..4).all(|a| painting[sticker(p, a)].is_none_or(|c| c == colors[a])) {
                by_home[p as usize][home(g, p) as usize].push(g);
            }
        }
    }
    let homes = Search::new(&by_home, deadline).homes;
    if let Some(p) = (0..N_POSITIONS).find(|&p| homes[p] == 0) {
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

    // The colors seen at each sticker in some matching state, as bit masks.
    let mut possible = [0u8; N_STICKERS];
    let record = |chosen: &[Option<Choice>; N_POSITIONS], possible: &mut [u8; N_STICKERS]| {
        for (p, c) in chosen.iter().enumerate() {
            if let Some((g, _)) = c {
                for (a, f) in piece_colors(*g, p as u8).into_iter().enumerate() {
                    possible[sticker(p as u8, a)] |= 1 << f as u8;
                }
            }
        }
    };
    // Every color each piece alone allows: what is shown when the search is cut
    // short, so nothing is ever filled in unproven.
    let allow_all = |possible: &mut [u8; N_STICKERS]| {
        for p in 0..N_POSITIONS {
            for g in by_home[p].iter().flatten() {
                for (a, f) in piece_colors(*g, p as u8).into_iter().enumerate() {
                    possible[sticker(p as u8, a)] |= 1 << f as u8;
                }
            }
        }
    };

    let mut first = Search::new(&by_home, deadline);
    match first.run() {
        Some(true) => record(&first.chosen, &mut possible),
        Some(false) => {
            out.problem = Some(match painting.iter().all(Option::is_some) {
                // A full painting: say exactly what is wrong.
                true => full_problem(painting),
                false => StickerError::NoState,
            });
            return out;
        }
        None => {
            out.exact = false;
            allow_all(&mut possible);
        }
    }

    'questions: for p in 0..N_POSITIONS {
        if !out.exact {
            break;
        }
        for h in 0..N_POSITIONS {
            for &g in &by_home[p][h] {
                let colors = piece_colors(g, p as u8);
                // Only a choice showing a color not yet seen could change anything.
                if (0..4).all(|a| possible[sticker(p as u8, a)] >> colors[a] as u8 & 1 == 1) {
                    continue;
                }
                let mut s = Search::new(&by_home, deadline);
                s.choose(p, (g, h as u8));
                match s.run() {
                    Some(true) => record(&s.chosen, &mut possible),
                    Some(false) => {}
                    None => {
                        out.exact = false;
                        allow_all(&mut possible);
                        break 'questions;
                    }
                }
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
    Oracle::from_stickers(&colors)
        .err()
        .unwrap_or(StickerError::NoState)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::twist::{Layer, Twist, cell_twists};

    fn scrambled(n: usize, seed: usize) -> Oracle {
        let mut all = Vec::new();
        for f in Face::ALL {
            for &(rot, _) in cell_twists(f) {
                for layer in [Layer::This, Layer::Both] {
                    all.push(Twist::new(f, rot, layer).unwrap());
                }
            }
        }
        let mut o = Oracle::SOLVED;
        for i in 0..n {
            o.twist(all[(i * 37 + seed * 101 + 11) % all.len()]);
        }
        o
    }

    fn painting(colors: &Colors) -> Painting {
        colors.map(Some)
    }

    #[test]
    fn solved_stickers_match_their_cells() {
        let s = Oracle::SOLVED.stickers();
        for (i, &c) in s.iter().enumerate() {
            assert_eq!(c, sticker_side(i));
        }
    }

    #[test]
    fn stickers_round_trip() {
        for seed in 0..30 {
            let o = scrambled(25, seed);
            assert_eq!(Oracle::from_stickers(&o.stickers()), Ok(o));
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
            Oracle::from_stickers(&c),
            Err(StickerError::ImpossiblePiece { position: 5 })
        );

        // One sticker recolored: the counts are off.
        let mut c = good;
        c[sticker(2, 3)] = c[sticker(2, 3)].opposite();
        assert!(matches!(
            Oracle::from_stickers(&c),
            Err(StickerError::ColorCount { .. })
        ));

        // One piece twisted in place (a third turn about its own corner).
        let p = 7;
        let h = (0..16).find(|&h| o.position_of(h) == p).unwrap();
        let v = position_vector(p);
        let turn = SignedPerm::rotations()
            .iter()
            .copied()
            .find(|r| r.apply(v) == v && r.order() == 3)
            .unwrap();
        let mut t = o;
        t.pieces[h as usize] = turn.compose(o.pieces[h as usize]);
        assert_eq!(
            Oracle::from_stickers(&t.stickers()),
            Err(StickerError::TwistedPiece)
        );

        // Two pieces swapped: the same rotation of 4-space can't do it alone, so
        // build it from a state that swaps two pieces and twists nothing else.
        let mut swapped = o;
        let (h1, h2) = (3, 9);
        let (p1, p2) = (o.position_of(h1), o.position_of(h2));
        // Rotations taking each piece to the other's position, keeping its colors
        // a real piece.
        let find = |h: u8, to: u8| {
            *SignedPerm::rotations()
                .iter()
                .find(|g| position_index(g.apply(position_vector(h))) == to)
                .unwrap()
        };
        swapped.pieces[h1 as usize] = find(h1, p2);
        swapped.pieces[h2 as usize] = find(h2, p1);
        let err = Oracle::from_stickers(&swapped.stickers()).unwrap_err();
        assert!(
            matches!(
                err,
                StickerError::SwappedPieces | StickerError::TwistedPiece
            ),
            "{err:?}"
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
            assert!(d.exact);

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
        // no way to give each its own; the matching sees it without searching.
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

    /// Random paintings (mostly impossible ones) never take much longer than the
    /// time limit, and anything filled in agrees with what was painted.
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
        assert!(worst < TIME_LIMIT * 3, "{worst:?}");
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
        let h = (0..16).find(|&h| o.position_of(h) == 7).unwrap();
        let v = position_vector(7);
        let turn = SignedPerm::rotations()
            .iter()
            .copied()
            .find(|r| r.apply(v) == v && r.order() == 3)
            .unwrap();
        let mut t = o;
        t.pieces[h as usize] = turn.compose(o.pieces[h as usize]);
        assert_eq!(
            deduce(&painting(&t.stickers())).problem,
            Some(StickerError::TwistedPiece)
        );
    }
}
