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

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::LazyLock;

use crate::geometry::{Axis, Face, SignedPerm, Vec4, cell_rotation};
use crate::twist::{Direction, Layer, PRINT_ORDER, Twist};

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

fn direction_faces(dir: Vec4) -> impl Iterator<Item = Face> {
    PRINT_ORDER
        .into_iter()
        .filter(move |&a| dir[a] != 0)
        .map(move |a| Face::from_axis(Axis::ALL[a], dir[a] > 0))
}

/// The axis letters of plane rotations.
const AXIS_LETTERS: [char; 4] = ['x', 'y', 'z', 'w'];

/// The rotation turning +`a` to +`b` (a quarter turn), or both to their negatives.
fn plane_rotation(a: usize, b: usize, half: bool) -> SignedPerm {
    let mut perm = [0, 1, 2, 3];
    let neg = if half {
        (1 << a) | (1 << b)
    } else {
        perm[a] = b as u8;
        perm[b] = a as u8;
        1 << b
    };
    SignedPerm::new(perm, neg).expect("a permutation")
}

/// Every plane rotation by name: quarter turns `ab` (both orders), then half turns
/// `ab2`.
fn plane_rotations() -> Vec<(String, SignedPerm)> {
    let mut out = Vec::new();
    for half in [false, true] {
        for (a, &la) in AXIS_LETTERS.iter().enumerate() {
            for (b, &lb) in AXIS_LETTERS.iter().enumerate() {
                if a == b || (half && b < a) {
                    continue;
                }
                let mut name: String = [la, lb].into_iter().collect();
                if half {
                    name.push('2');
                }
                out.push((name, plane_rotation(a, b, half)));
            }
        }
    }
    out
}

/// How a whole-puzzle rotation is written: as few plane rotations as make it
/// (one if it is in a plane), the first such in `plane_rotations` order. Any of
/// the 192 rotations can be written; one that fixes a cell takes at most two. Panics if
/// `r` is a reflection.
pub fn format_rotation(r: SignedPerm) -> String {
    static NAMES: LazyLock<HashMap<SignedPerm, String>> = LazyLock::new(|| {
        let planes = plane_rotations();
        let mut names = HashMap::from([(SignedPerm::IDENTITY, String::new())]);
        let mut frontier = vec![SignedPerm::IDENTITY];
        // Breadth first, so each rotation gets a shortest spelling.
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for r in frontier {
                for (name, p) in &planes {
                    let q = p.compose(r);
                    if !names.contains_key(&q) {
                        let prefix = &names[&r];
                        let spelled = if prefix.is_empty() {
                            name.clone()
                        } else {
                            format!("{prefix} {name}")
                        };
                        names.insert(q, spelled);
                        next.push(q);
                    }
                }
            }
            frontier = next;
        }
        names
    });
    NAMES.get(&r).expect("a rotation, not a reflection").clone()
}

/// A plane rotation token (`xy`, `zw2`, `yx'`), if `s` is one.
fn parse_plane_rotation(s: &str) -> Option<Result<Twist, ParseTwistError>> {
    let mut chars = s.chars();
    let axis = |c: Option<char>| c.and_then(|c| AXIS_LETTERS.iter().position(|&l| l == c));
    let (a, b) = (axis(chars.next())?, axis(chars.next())?);
    let rest: String = chars.collect();
    let (half, inverse) = match rest.as_str() {
        "" => (false, false),
        "'" => (false, true),
        "2" | "2'" => (true, false),
        _ => return Some(Err(ParseTwistError::UnexpectedSuffix(s.into()))),
    };
    if a == b {
        return Some(Err(ParseTwistError::InvalidDirection(s.into())));
    }
    let r = plane_rotation(a, b, half);
    let r = if inverse { r.inverse() } else { r };
    // Stored as a both-layer twist of a cell on an axis the rotation leaves alone.
    let fixed = (0..4)
        .find(|&i| i != a && i != b)
        .expect("two axes are fixed");
    let face = Face::from_axis(Axis::ALL[fixed], true);
    Some(Twist::new(face, r, Layer::Both).ok_or_else(|| ParseTwistError::DoesNothing(s.into())))
}

fn format_standard(t: &Twist) -> String {
    if t.is_rotation() {
        return format_rotation(t.rotation());
    }
    let mut s = String::new();
    s.push(t.face().symbol());
    let d = t.direction();
    s.extend(direction_faces(d.dir).map(Face::symbol));
    if d.double {
        s.push('2');
    }
    s
}

fn parse_standard(s: &str) -> Result<Twist, ParseTwistError> {
    if let Some(r) = parse_plane_rotation(s) {
        return r;
    }
    let err_layers = || ParseTwistError::InvalidLayers(s.into());
    let (layer, rest) = match s.strip_prefix('{') {
        Some(rest) => {
            let (mask, rest) = rest.split_once('}').ok_or_else(err_layers)?;
            let layer = match mask {
                "1" => Layer::This,
                "2" => Layer::Other,
                "1-2" | "1,2" | "2,1" => Layer::Both,
                _ => return Err(err_layers()),
            };
            (layer, rest)
        }
        None => (Layer::This, s),
    };

    let mut chars = rest.chars().peekable();
    let face_char = chars.next().ok_or(ParseTwistError::Empty)?;
    let face =
        Face::from_symbol(face_char).ok_or_else(|| ParseTwistError::InvalidFace(s.into()))?;

    let mut dir: Vec4 = [0; 4];
    let mut axes_used = 1u8 << face.axis().index();
    let mut n_dir = 0;
    while let Some(f) = chars.peek().and_then(|&c| Face::from_symbol(c)) {
        chars.next();
        let bit = 1 << f.axis().index();
        if axes_used & bit != 0 {
            return Err(ParseTwistError::InvalidDirection(s.into()));
        }
        axes_used |= bit;
        dir[f.axis().index()] = f.sign();
        n_dir += 1;
    }
    if n_dir == 0 {
        return Err(ParseTwistError::MissingDirection(s.into()));
    }

    let double = chars.next_if_eq(&'2').is_some();
    let inverse = chars.next_if_eq(&'\'').is_some();
    if chars.next().is_some() {
        return Err(ParseTwistError::UnexpectedSuffix(s.into()));
    }

    let twist = Twist::from_direction(face, Direction { dir, double }, layer)
        .ok_or_else(|| ParseTwistError::DoesNothing(s.into()))?;
    Ok(if inverse { twist.inverse() } else { twist })
}

/// MC4D's sticker numbering for the 2^4: 27 slots per cell, cells in MC4D order.
fn mc4d_slots() -> &'static [Option<(Face, Vec4)>] {
    static SLOTS: LazyLock<Vec<Option<(Face, Vec4)>>> = LazyLock::new(|| {
        const ORDER: [Face; 8] = [
            Face::I,
            Face::B,
            Face::D,
            Face::L,
            Face::R,
            Face::U,
            Face::F,
            Face::O,
        ];
        let mut coords: Vec<[i8; 3]> = Vec::new();
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    coords.push([x, y, z]);
                }
            }
        }
        // Corners, then edges, then centers, then the core.
        coords.sort_by_key(|c| std::cmp::Reverse(c.iter().map(|x| x * x).sum::<i8>()));
        ORDER
            .into_iter()
            .flat_map(|face| {
                let axes: Vec<usize> = (0..4).rev().filter(|&a| a != face.axis().index()).collect();
                coords.iter().map(move |c| {
                    let mut dir = [0; 4];
                    for i in 0..3 {
                        dir[axes[i]] = -c[i];
                    }
                    (dir != [0; 4]).then_some((face, dir))
                })
            })
            .collect()
    });
    &SLOTS
}

fn parse_mc4d(s: &str) -> Result<Twist, ParseTwistError> {
    let err = || ParseTwistError::InvalidMc4d(s.into());
    let parts: Vec<&str> = s.split(',').collect();
    let [id, amount, mask] = parts[..] else {
        return Err(err());
    };
    let id: usize = id.parse().map_err(|_| err())?;
    let amount: i8 = amount.parse().map_err(|_| err())?;
    let layer = match mask {
        "1" => Layer::This,
        "2" => Layer::Other,
        "3" => Layer::Both,
        _ => return Err(err()),
    };
    let (face, dir) = mc4d_slots().get(id).copied().flatten().ok_or_else(err)?;
    let double = match amount.unsigned_abs() {
        1 => false,
        2 => true,
        _ => return Err(err()),
    };
    let twist = Twist::from_direction(face, Direction { dir, double }, layer)
        .ok_or_else(|| ParseTwistError::DoesNothing(s.into()))?;
    Ok(if amount < 0 { twist.inverse() } else { twist })
}

/// Formats in MC4D notation. Face half turns are written as two quarter turns.
fn format_mc4d(t: &Twist) -> String {
    let mask = if t.layer() == Layer::Both { 3 } else { 1 };
    let slots = mc4d_slots();
    let find = |want: fn(crate::geometry::SignedPerm) -> crate::geometry::SignedPerm| {
        slots.iter().position(|slot| {
            slot.is_some_and(|(face, dir)| {
                face == t.face() && cell_rotation(face, dir).map(want) == Some(t.rotation())
            })
        })
    };
    if let Some(id) = find(|r| r) {
        format!("{id},1,{mask}")
    } else {
        let id = find(|r| r.compose(r)).expect("every twist is a slot or a doubled slot");
        format!("{id},1,{mask} {id},1,{mask}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Twist {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn all_twists() -> Vec<Twist> {
        let mut v = Vec::new();
        for face in Face::ALL {
            for &(rot, _) in crate::twist::cell_twists(face) {
                for layer in [Layer::This, Layer::Other, Layer::Both] {
                    v.push(Twist::new(face, rot, layer).unwrap());
                }
            }
        }
        v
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
    fn other_layer_formats_correctly() {
        for face in Face::ALL {
            for &(rot, _) in crate::twist::cell_twists(face) {
                let t = Twist::new(face, rot, Layer::Other).unwrap();
                let reparsed: Twist = t.to_string().parse().unwrap();
                let mut a = crate::oracle::Oracle::SOLVED;
                let mut b = a;
                a.twist(t);
                b.twist(reparsed);
                assert_eq!(a, b);
            }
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
        assert_eq!(xy.apply(Face::R.vector()), Face::U.vector());
        assert_eq!(xy.apply(Face::U.vector()), Face::L.vector());
        assert_eq!(xy.apply(Face::O.vector()), Face::O.vector());
        assert_eq!(t("yx"), t("xy").inverse());
        assert_eq!(t("xy'"), t("yx"));
        assert_eq!(t("yw").rotation().apply(Face::U.vector()), Face::O.vector());
        assert_eq!(
            t("xw2").rotation().apply(Face::O.vector()),
            Face::I.vector()
        );
        assert_eq!(t("xw2"), t("wx2"));
        // Every rotation has a name of at most two plane rotations, and only single
        // plane rotations get one token.
        let rotations: std::collections::HashSet<Twist> = all_twists()
            .into_iter()
            .filter(Twist::is_rotation)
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
        let slots = mc4d_slots();
        assert_eq!(slots.len(), 216);
        assert_eq!(slots.iter().filter(|s| s.is_some()).count(), 208);
        for tw in all_twists() {
            let s = Notation::Mc4d.format_twist(&tw);
            let parsed = Notation::Mc4d.parse_sequence(&s).unwrap();
            let mut a = crate::oracle::Oracle::SOLVED;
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
        assert_eq!(parse_sequence("4,-1,3").unwrap()[0].layer(), Layer::Both);
        let empty = Notation::detect("").parse_twist("");
        assert_eq!(empty, Err(ParseTwistError::Empty));
    }
}
