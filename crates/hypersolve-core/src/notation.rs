//! Twist notation: hypercubing.xyz standard notation and MC4D log notation.
//!
//! Standard notation is `[{layers}]` + cell + 1–3 neighboring cells + `[2]` + `[']`,
//! e.g. `RU`, `{2}RU'`, `{1-2}IF2`, `RUFO`. MC4D notation is `sticker,amount,mask`.
//!
//! Whole-puzzle rotations are written as rotations in a plane: `xy` turns the
//! positive x side (R) to the positive y side (U), `xy2` is the half turn, and `yx`
//! is the inverse of `xy`. A rotation that isn't in one plane (such as a third turn
//! about a corner) is written as two, e.g. `xy zx`. The cell form (`{1-2}RU`) is
//! still accepted as input.

use std::fmt;
use std::str::FromStr;
use std::sync::LazyLock;

use crate::geometry::{Axis, Face, SignedPerm};
use crate::twist::{Handle, Twist};

/// A twist notation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum Notation {
    /// [hypercubing.xyz](https://hypercubing.xyz/notation/) notation.
    #[default]
    Standard,
    /// The twist format of [MC4D](https://superliminal.com/cube/) log files.
    Mc4d,
}

/// Error parsing a twist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseTwistError {
    Empty,
    InvalidLayers(String),
    InvalidFace(String),
    MissingDirection(String),
    InvalidDirection(String),
    DoesNothing(String),
    UnexpectedSuffix(String),
    InvalidMc4d(String),
}

impl fmt::Display for ParseTwistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseTwistError::Empty => write!(f, "empty twist"),
            ParseTwistError::InvalidLayers(s) => write!(f, "invalid layer mask in `{s}`"),
            ParseTwistError::InvalidFace(s) => write!(f, "invalid cell in `{s}`"),
            ParseTwistError::MissingDirection(s) => write!(f, "missing twist direction in `{s}`"),
            ParseTwistError::InvalidDirection(s) => write!(f, "invalid twist direction in `{s}`"),
            ParseTwistError::DoesNothing(s) => write!(f, "twist `{s}` does nothing"),
            ParseTwistError::UnexpectedSuffix(s) => write!(f, "unexpected suffix in `{s}`"),
            ParseTwistError::InvalidMc4d(s) => write!(f, "invalid MC4D twist `{s}`"),
        }
    }
}

impl std::error::Error for ParseTwistError {}

impl Notation {
    /// Guesses the notation of one twist token.
    pub fn detect(s: &str) -> Notation {
        if !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_digit() || c == ',' || c == '-')
        {
            Notation::Mc4d
        } else {
            Notation::Standard
        }
    }

    pub fn parse_twist(self, s: &str) -> Result<Twist, ParseTwistError> {
        match self {
            Notation::Standard => parse_standard(s),
            Notation::Mc4d => parse_mc4d(s),
        }
    }

    /// Parses whitespace-separated twists.
    pub fn parse_sequence(self, s: &str) -> Result<Vec<Twist>, ParseTwistError> {
        s.split_whitespace().map(|t| self.parse_twist(t)).collect()
    }

    /// Whitespace-separated tokens that make this twist: usually one, but two for a face
    /// half turn in MC4D notation and for some whole-puzzle rotations in standard.
    pub fn format_twist(self, t: &Twist) -> String {
        match self {
            Notation::Standard => format_standard(t),
            Notation::Mc4d => format_mc4d(t),
        }
    }

    pub fn format_sequence<'a>(self, twists: impl IntoIterator<Item = &'a Twist>) -> String {
        twists
            .into_iter()
            .map(|t| self.format_twist(t))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Parses whitespace-separated twists, detecting the notation of each.
pub fn parse_sequence(s: &str) -> Result<Vec<Twist>, ParseTwistError> {
    s.split_whitespace().map(str::parse).collect()
}

impl FromStr for Twist {
    type Err = ParseTwistError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Notation::detect(s).parse_twist(s)
    }
}

impl fmt::Display for Twist {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", format_standard(self))
    }
}

/// The axis letters of plane rotations.
const AXIS_LETTERS: [char; 4] = ['x', 'y', 'z', 'w'];

/// How a rotation of the whole puzzle is written: as few plane rotations as make it, in the
/// order they are done (one if it is in a plane, and at most two if it keeps a cell in place).
/// Panics if `r` is a reflection.
pub fn format_rotation(r: SignedPerm) -> String {
    assert!(r.is_rotation());
    let positive = |a: usize| Face::from_axis(Axis::ALL[a], true);
    let mut names = Vec::new();
    let mut name = |a: usize, b: usize, turns: &str| {
        names.push(format!("{}{}{turns}", AXIS_LETTERS[a], AXIS_LETTERS[b]));
    };
    // First put the axes in place: each quarter turn does what `left` does to one of them.
    let mut left = r;
    for i in 0..4 {
        while left.perm()[i] as usize != i {
            let (j, sign) = left.image(i);
            let (a, b) = if sign > 0 { (i, j) } else { (j, i) };
            name(a, b, "");
            let quarter = SignedPerm::quarter_turn(positive(a), positive(b));
            left = left.compose(quarter.inverse());
        }
    }
    // Then an even number of them are reversed, which half turns do two at a time.
    let reversed: Vec<usize> = (0..4).filter(|i| left.neg() >> i & 1 == 1).collect();
    for pair in reversed.chunks(2) {
        name(pair[0], pair[1], "2");
    }
    names.join(" ")
}

/// A plane rotation token (`xy`, `zw2`, `yx'`), if `s` is one.
fn parse_plane_rotation(s: &str) -> Option<Result<Twist, ParseTwistError>> {
    let mut chars = s.chars();
    let mut cell = || {
        let letter = chars.next()?;
        let axis = AXIS_LETTERS.iter().position(|&l| l == letter)?;
        Some(Face::from_axis(Axis::ALL[axis], true))
    };
    let (a, b) = (cell()?, cell()?);
    let turns = match chars.as_str() {
        "" => 1,
        "'" => 3,
        "2" | "2'" => 2,
        _ => return Some(Err(ParseTwistError::UnexpectedSuffix(s.into()))),
    };
    if a == b {
        return Some(Err(ParseTwistError::InvalidDirection(s.into())));
    }
    let quarter = SignedPerm::quarter_turn(a, b);
    let rotation = (1..turns).fold(quarter, |r, _| quarter.compose(r));
    Some(Ok(
        Twist::of_puzzle(rotation).expect("two axes stay in place")
    ))
}

/// The layers of a cell's axis that are turned.
#[derive(Copy, Clone)]
enum Layers {
    /// The cell's own.
    This,
    /// The opposite one, as seen from the cell.
    Other,
    Both,
}

impl Layers {
    /// What is written as `twist`, but of these layers.
    fn of(self, twist: Twist) -> Twist {
        match self {
            Layers::This => twist,
            Layers::Other => twist.across(),
            Layers::Both => twist.whole(),
        }
    }
}

fn format_standard(t: &Twist) -> String {
    if t.is_rotation() {
        return format_rotation(t.rotation());
    }
    let (handle, times) = t.handle();
    let mut s = String::from(handle.cell().symbol());
    s.extend(handle.neighbors().map(Face::symbol));
    if times == 2 {
        s.push('2');
    }
    s
}

fn parse_standard(s: &str) -> Result<Twist, ParseTwistError> {
    if let Some(r) = parse_plane_rotation(s) {
        return r;
    }
    let err_layers = || ParseTwistError::InvalidLayers(s.into());
    let (layers, rest) = match s.strip_prefix('{') {
        Some(rest) => {
            let (mask, rest) = rest.split_once('}').ok_or_else(err_layers)?;
            let layers = match mask {
                "1" => Layers::This,
                "2" => Layers::Other,
                "1-2" | "1,2" | "2,1" => Layers::Both,
                _ => return Err(err_layers()),
            };
            (layers, rest)
        }
        None => (Layers::This, s),
    };

    let mut chars = rest.chars().peekable();
    let face_char = chars.next().ok_or(ParseTwistError::Empty)?;
    let face =
        Face::from_symbol(face_char).ok_or_else(|| ParseTwistError::InvalidFace(s.into()))?;

    let mut dir = [0; 4];
    while let Some(f) = chars.peek().and_then(|&c| Face::from_symbol(c)) {
        chars.next();
        let along = &mut dir[f.axis().index()];
        if *along != 0 || f.axis() == face.axis() {
            return Err(ParseTwistError::InvalidDirection(s.into()));
        }
        *along = f.sign();
    }
    let handle =
        Handle::new(face, dir).ok_or_else(|| ParseTwistError::MissingDirection(s.into()))?;

    let mut times = 1 + i8::from(chars.next_if_eq(&'2').is_some());
    if chars.next_if_eq(&'\'').is_some() {
        times = -times;
    }
    if chars.next().is_some() {
        return Err(ParseTwistError::UnexpectedSuffix(s.into()));
    }

    let twist = handle.twist(times);
    let twist = twist.ok_or_else(|| ParseTwistError::DoesNothing(s.into()))?;
    Ok(layers.of(twist))
}

/// The handle at each of MC4D's sticker numbers for the 2^4: 27 for each cell, the last one
/// inside it.
fn mc4d_handles() -> &'static [Option<Handle>] {
    static HANDLES: LazyLock<Vec<Option<Handle>>> = LazyLock::new(|| {
        use Face::*;
        // Corners, then edges, then faces, then the inside.
        let each = |i: i8| [i / 9, i / 3 % 3, i % 3].map(|x| 1 - x);
        let mut places: Vec<[i8; 3]> = (0..27).map(each).collect();
        places.sort_by_key(|p| p.iter().filter(|&&x| x == 0).count());
        let handles = [I, B, D, L, R, U, F, O].into_iter().flat_map(|cell| {
            let axes = (0..4).rev().filter(move |&a| a != cell.axis().index());
            places.iter().map(move |&place| {
                let mut dir = [0; 4];
                for (a, x) in axes.clone().zip(place) {
                    dir[a] = x;
                }
                Handle::new(cell, dir)
            })
        });
        handles.collect()
    });
    &HANDLES
}

fn parse_mc4d(s: &str) -> Result<Twist, ParseTwistError> {
    let err = || ParseTwistError::InvalidMc4d(s.into());
    let parts: Vec<&str> = s.split(',').collect();
    let [id, times, mask] = parts[..] else {
        return Err(err());
    };
    let id: usize = id.parse().map_err(|_| err())?;
    let times: i8 = times.parse().map_err(|_| err())?;
    if !matches!(times.unsigned_abs(), 1 | 2) {
        return Err(err());
    }
    let layers = match mask {
        "1" => Layers::This,
        "2" => Layers::Other,
        "3" => Layers::Both,
        _ => return Err(err()),
    };
    let handle = mc4d_handles().get(id).copied().flatten().ok_or_else(err)?;
    let twist = handle.twist(times);
    let twist = twist.ok_or_else(|| ParseTwistError::DoesNothing(s.into()))?;
    Ok(layers.of(twist))
}

/// Formats in MC4D notation. Face half turns are written as two quarter turns.
fn format_mc4d(t: &Twist) -> String {
    let (handle, times) = t.handle();
    let id = mc4d_handles().iter().position(|&h| h == Some(handle));
    let id = id.expect("every handle has a number");
    let mask = if t.is_rotation() { 3 } else { 1 };
    vec![format!("{id},1,{mask}"); usize::from(times)].join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Twist {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn all_twists() -> Vec<Twist> {
        let cells = Face::ALL.into_iter().flat_map(Twist::all);
        cells.flat_map(|t| [t, t.whole()]).collect()
    }

    #[test]
    fn formats() {
        assert_eq!(t("IR").to_string(), "IR");
        assert_eq!(t("{2}IR").to_string(), "OL");
        assert_eq!(t("RF").to_string(), "RF");
        // Whole-puzzle rotations, as plane rotations: R about F fixes x and z.
        assert_eq!(t("{1-2}RF").to_string(), "yw");
        assert_eq!(t("{1-2}RF2").to_string(), "yw2");
        assert_eq!(t("RUFO").to_string(), "RUFO");
        assert_eq!(t("BURI").to_string(), "BURI");
        assert_eq!(t("RU2").to_string(), "RU2");
        assert_eq!(t("RD2").to_string(), "RU2");
        assert_eq!(t("RU'").to_string(), "RD");
    }

    #[test]
    fn parses() {
        assert_eq!(t("{1}RU"), t("RU"));
        assert_eq!(t("{1,2}RU"), t("{1-2}RU"));
        assert_eq!(t("RUFO2"), t("RUFO").inverse());
        assert_eq!(t("RUFO2"), t("RUFO'"));
        assert_eq!(t("RFU"), t("RUF"));
        assert_eq!(t("IFL'"), t("IFL").inverse());
        assert_eq!(t("RUF"), t("RDB"));
        assert_eq!(t("{1-2}RU"), t("{1-2}LD"));
        for bad in [
            "", "X", "R", "RR", "RL", "RU3", "RUF2", "{3}RU", "RU''", "{1-2RU",
        ] {
            assert!(bad.parse::<Twist>().is_err(), "{bad} should not parse");
        }
    }

    /// `{2}` twists turn the opposite layer exactly like the named cell would.
    #[test]
    fn other_layer_turns_the_same_way() {
        for twist in Face::ALL.into_iter().flat_map(Twist::all) {
            let other = t(&format!("{{2}}{twist}"));
            assert_eq!(other.face(), twist.face().opposite());
            assert_eq!(other.rotation(), twist.rotation());
        }
    }

    /// Every rotation is written as it is, with as few plane rotations as can make it.
    #[test]
    fn rotations_are_written_shortest() {
        let planes: Vec<SignedPerm> = ["x", "y", "z", "w"]
            .iter()
            .flat_map(|a| ["x", "y", "z", "w"].map(|b| format!("{a}{b}")))
            .flat_map(|ab| [ab.clone(), ab + "2"])
            .filter_map(|name| Some(name.parse::<Twist>().ok()?.rotation()))
            .collect();
        let mut reached = std::collections::HashMap::from([(SignedPerm::IDENTITY, 0)]);
        for n in 1..=4 {
            for r in reached.keys().copied().collect::<Vec<_>>() {
                for p in &planes {
                    reached.entry(p.compose(r)).or_insert(n);
                }
            }
        }
        for r in SignedPerm::rotations() {
            let twists = parse_sequence(&format_rotation(*r)).unwrap();
            let made = twists.iter().map(|t| t.rotation());
            assert_eq!(made.fold(SignedPerm::IDENTITY, |r, t| t.compose(r)), *r);
            assert_eq!(twists.len(), reached[r], "{r:?}");
        }
    }

    #[test]
    fn standard_round_trips() {
        for tw in all_twists() {
            let text = tw.to_string();
            if tw.is_rotation() && text.contains(' ') {
                // Two plane rotations making the one rotation.
                let parts = parse_sequence(&text).unwrap();
                let total = parts[1].rotation().compose(parts[0].rotation());
                assert_eq!(total, tw.rotation(), "{text}");
            } else {
                assert_eq!(t(&text), tw, "{text}");
            }
        }
    }

    /// `ab` turns +a to +b, so `xy` takes the R cell to U; `ba` and `ab'` undo it.
    #[test]
    fn plane_rotations_follow_hypercubing_xyz() {
        let xy = t("xy").rotation();
        assert_eq!(xy.face(Face::R), Face::U);
        assert_eq!(xy.face(Face::U), Face::L);
        assert_eq!(xy.face(Face::O), Face::O);
        assert_eq!(t("yx"), t("xy").inverse());
        assert_eq!(t("xy'"), t("yx"));
        assert_eq!(t("yw").rotation().face(Face::U), Face::O);
        assert_eq!(t("xw2").rotation().face(Face::O), Face::I);
        assert_eq!(t("xw2"), t("wx2"));
        // Every rotation has a name of at most two plane rotations, and only single
        // plane rotations get one token.
        let rotations: std::collections::HashSet<Twist> = all_twists()
            .into_iter()
            .filter(|t| t.is_rotation())
            .collect();
        let single = rotations
            .iter()
            .filter(|r| !r.to_string().contains(' '))
            .count();
        assert_eq!(single, 12 + 6);
        for bad in ["xx", "xy3", "xyz", "x"] {
            assert!(bad.parse::<Twist>().is_err(), "{bad} should not parse");
        }
    }

    #[test]
    fn mc4d_round_trips() {
        let slots = mc4d_handles();
        assert_eq!(slots.len(), 216);
        assert_eq!(slots.iter().filter(|s| s.is_some()).count(), 208);
        for tw in all_twists() {
            let s = Notation::Mc4d.format_twist(&tw);
            let parsed = Notation::Mc4d.parse_sequence(&s).unwrap();
            let mut a = crate::Puzzle::SOLVED;
            let mut b = a;
            a.twist(tw);
            for p in parsed {
                b.twist(p);
            }
            assert_eq!(a, b, "{tw} -> {s}");
        }
    }

    #[test]
    fn detects_notation() {
        assert_eq!(parse_sequence("RU 12,1,1 {2}IF").unwrap().len(), 3);
        assert_eq!(
            parse_sequence("4,-1,3").unwrap()[0].to_string(),
            t("4,-1,3").whole().to_string()
        );
        let empty = Notation::detect("").parse_twist("");
        assert_eq!(empty, Err(ParseTwistError::Empty));
    }
}
