use std::fmt::Debug;

use strum::{EnumCount, VariantArray};

use super::*;

/// Layer(s) grabbed when twisting
#[derive(
    Debug,
    Copy,
    Clone,
    PartialEq,
    Eq,
    num_enum::TryFromPrimitive,
    Hash,
    strum::EnumCount,
    strum::VariantArray,
    const_gen::CompileConst,
)]
#[repr(u8)]
pub enum Layer {
    This = 1,
    Other = 2,
    Both = 3,
}

impl Layer {
    /// Returns the opposite of the selected layers
    pub const fn opposite(&self) -> Option<Self> {
        use Layer::*;
        match self {
            This => Some(Other),
            Other => Some(This),
            Both => None,
        }
    }
}

/// A twist that can be applied to a [`Cube`]
///
/// Twists are defined by a face, direction, and a layer:
/// * [`Face`] determines which face of the hypercube is gripped
/// * [`TwistDirection`] determines how the 3D slice is twisted
/// * [`Layer`] determines which layers are gripped
#[derive(Copy, Clone, PartialEq, Eq, const_gen::CompileConst)]
pub struct Twist {
    pub face: Face,
    pub direction: TwistDirection,
    pub layer: Layer,
}

impl Debug for Twist {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", Notation::Standard.format_twist(self))
    }
}

impl std::str::FromStr for Twist {
    type Err = ParseTwistError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let notation = if s
            .chars()
            .all(|c| c.is_ascii_punctuation() || c.is_ascii_digit())
        {
            // string is likely in MC4D notation
            Notation::MC4D
        } else if s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c.is_ascii_punctuation())
        {
            // string is likely in standard notation
            Notation::Standard
        } else {
            // unknown notation
            return Err(ParseTwistError::UnrecognizedNotation(s.into()));
        };

        notation.parse_twist(s)
    }
}

impl Twist {
    /// All possible twists
    pub const ALL_TWISTS: [Twist; Face::COUNT * TwistDirection::COUNT] =
        const_arr!([Twist; Face::COUNT * TwistDirection::COUNT], |i| {
            let face_index = i / TwistDirection::COUNT;
            let twist_direction_index = i % TwistDirection::COUNT;

            Twist::new(
                Face::VARIANTS[face_index],
                TwistDirection::VARIANTS[twist_direction_index],
                Layer::This,
            )
        });

    /// Creates a new twist
    pub const fn new(face: Face, direction: TwistDirection, layer: Layer) -> Twist {
        Twist {
            face,
            direction,
            layer,
        }
    }

    /// Returns whether this twist affects the piece at a given location
    pub const fn affects_piece_at(&self, piece: PieceLocation) -> bool {
        piece.is_affected_by_twist(self)
    }

    /// Returns the face this twist is on
    pub const fn face(&self) -> Face {
        self.face
    }

    /// Returns the twist that undoes this twist
    ///
    /// Not to be confused with [`reverse()`](#method.reverse)
    pub const fn inverse(&self) -> Self {
        Self::new(self.face, self.direction.reverse(), self.layer)
    }

    /// Returns the twist with the opposite layer mask
    ///
    /// Not to be confused with [`inverse()`](#method.inverse)
    pub const fn reverse(&self) -> Option<Self> {
        if let Some(new_layer) = self.layer.opposite() {
            Some(Self::new(self.face, self.direction, new_layer))
        } else {
            None
        }
    }

    /// Composes two cube rotations into another cube rotation.
    ///
    /// Returns `None` if either twist is not a cube rotation or if the
    /// composition cannot be represented by a single [`Twist`].
    pub const fn compose_cube_rot(&self, then: Twist) -> Option<Twist> {
        if !(self.is_cube_rotation() && then.is_cube_rotation()) {
            return None;
        }

        // The images of the four positive faces uniquely identify a cube
        // rotation. Compose the rotations on that basis, then find the single
        // twist (if any) with the same images.
        let basis = Piece::new([Face::R, Face::U, Face::F, Face::O]);
        let composed = basis.twist(*self).twist(then);

        let mut face_index = 0;
        while face_index < Face::COUNT {
            let mut direction_index = 0;
            while direction_index < TwistDirection::COUNT {
                let candidate = Self::new(
                    Face::VARIANTS[face_index],
                    TwistDirection::VARIANTS[direction_index],
                    Layer::Both,
                );

                if basis.twist(candidate).const_eq(&composed) {
                    return Some(candidate);
                }

                direction_index += 1;
            }
            face_index += 1;
        }

        None
    }

    /// Conjugates the twist by a given cube rotation. If the twist is not a cube rotation then
    /// `None` is returned.
    ///
    /// Computes gag<sup>-1</sup>.
    pub const fn conjugate(&self, by: Twist) -> Option<Twist> {
        if !by.is_cube_rotation() {
            return None;
        }

        const fn rotate_face(face: Face, by: Twist) -> Face {
            Piece::new([face; 4]).twist(by).faces[0]
        }

        let face = rotate_face(self.face, by);
        let old_basis = self.face.basis_faces();
        let new_basis = face.basis_faces();
        let old_signs = self.direction.signs_within_face();
        let mut new_signs = [0; 3];

        // A cube rotation maps the three basis axes of the old face to the
        // three basis axes of the new face. Apply that signed permutation to
        // the direction vector.
        let mut i = 0;
        while i < 3 {
            let old_sign = match old_signs[i] {
                ZeroOrSign::Zero => {
                    i += 1;
                    continue;
                }
                ZeroOrSign::Pos => Sign::Pos,
                ZeroOrSign::Neg => Sign::Neg,
            };
            let old_basis_face = match old_sign {
                Sign::Pos => old_basis[i],
                Sign::Neg => old_basis[i].opposite(),
            };
            let rotated_basis_face = rotate_face(old_basis_face, by);

            let mut j = 0;
            while j < 3 {
                if new_basis[j].axis() as u8 == rotated_basis_face.axis() as u8 {
                    new_signs[j] = if new_basis[j].sign() as u8 == rotated_basis_face.sign() as u8 {
                        1
                    } else {
                        -1
                    };
                }
                j += 1;
            }
            i += 1;
        }

        let direction = match TwistDirection::from_signs_within_face(new_signs) {
            Some(direction) => direction,
            // A signed permutation of a nonzero direction cannot be zero.
            None => unsafe { std::hint::unreachable_unchecked() },
        };
        let direction = if self.direction.is_double() {
            match direction.double() {
                Some(direction) => direction,
                // Conjugation preserves the order of a rotation.
                None => unsafe { std::hint::unreachable_unchecked() },
            }
        } else {
            direction
        };

        Some(Self::new(face, direction, self.layer))
    }

    /// Returns whether this twist is a cube rotation
    pub const fn is_cube_rotation(&self) -> bool {
        self.layer as u8 == Layer::Both as u8
    }

    /// Returns the string for this move in the given notation
    pub fn to_notation(&self, notation: Notation) -> String {
        notation.format_twist(self)
    }
}

/// 3D Twist directions
///
/// Taken from [Hyperspeedcube](https://github.com/HactarCE/Hyperspeedcube) with some modifications
#[derive(
    Debug,
    Default,
    Copy,
    Clone,
    PartialEq,
    Eq,
    Hash,
    strum::EnumString,
    strum::VariantArray,
    strum::EnumCount,
    strum::EnumIter,
    const_gen::CompileConst,
)]
#[repr(u8)]
#[allow(clippy::upper_case_acronyms)]
pub enum TwistDirection {
    /// 90-degree face (2c) twist clockwise around `R`
    #[default]
    R,
    /// 90-degree face (2c) twist clockwise around `L`
    L,
    /// 90-degree face (2c) twist clockwise around `U`
    U,
    /// 90-degree face (2c) twist clockwise around `D`
    D,
    /// 90-degree face (2c) twist clockwise around `F`
    F,
    /// 90-degree face (2c) twist clockwise around `B`
    B,

    /// 180-degree face (2c) twist clockwise around `R`
    R2,
    /// 180-degree face (2c) twist clockwise around `L`
    L2,
    /// 180-degree face (2c) twist clockwise around `U`
    U2,
    /// 180-degree face (2c) twist clockwise around `D`
    D2,
    /// 180-degree face (2c) twist clockwise around `F`
    F2,
    /// 180-degree face (2c) twist clockwise around `B`
    B2,

    /// 180-degree edge (3c) twist clockwise around `UF`
    UF,
    /// 180-degree edge (3c) twist clockwise around `DB`
    DB,
    /// 180-degree edge (3c) twist clockwise around `UR`
    UR,
    /// 180-degree edge (3c) twist clockwise around `DL`
    DL,
    /// 180-degree edge (3c) twist clockwise around `FR`
    FR,
    /// 180-degree edge (3c) twist clockwise around `BL`
    BL,
    /// 180-degree edge (3c) twist clockwise around `DF`
    DF,
    /// 180-degree edge (3c) twist clockwise around `UB`
    UB,
    /// 180-degree edge (3c) twist clockwise around `UL`
    UL,
    /// 180-degree edge (3c) twist clockwise around `DR`
    DR,
    /// 180-degree edge (3c) twist clockwise around `BR`
    BR,
    /// 180-degree edge (3c) twist clockwise around `FL`
    FL,

    /// 120-degree corner (4c) twist clockwise around `UFR`
    UFR,
    /// 120-degree corner (4c) twist clockwise around `DBL`
    DBL,
    /// 120-degree corner (4c) twist clockwise around `UFL`
    UFL,
    /// 120-degree corner (4c) twist clockwise around `DBR` (equivalent: z'x)
    DBR,
    /// 120-degree corner (4c) twist clockwise around `DFR`
    DFR,
    /// 120-degree corner (4c) twist clockwise around `UBL` (equivalent: z'y)
    UBL,
    /// 120-degree corner (4c) twist clockwise around `UBR`
    UBR,
    /// 120-degree corner (4c) twist clockwise around `DFL` (equivalent: y'z)
    DFL,
}

impl TwistDirection {
    pub const fn dirs_3d(self) -> &'static [(Axis, Sign)] {
        use Axis::*;
        use Sign::*;
        use TwistDirection::*;

        match self {
            R => &[(X, Pos)],
            L => &[(X, Neg)],
            U => &[(Y, Pos)],
            D => &[(Y, Neg)],
            F => &[(Z, Pos)],
            B => &[(Z, Neg)],

            R2 => &[(X, Pos), (X, Pos)],
            L2 => &[(X, Neg), (X, Neg)],
            U2 => &[(Y, Pos), (Y, Pos)],
            D2 => &[(Y, Neg), (Y, Neg)],
            F2 => &[(Z, Pos), (Z, Pos)],
            B2 => &[(Z, Neg), (Z, Neg)],

            UF => &[(X, Pos), (Y, Pos), (Y, Pos)],
            DB => &[(X, Pos), (Y, Neg), (Y, Neg)],
            UR => &[(Z, Pos), (X, Pos), (X, Pos)],
            DL => &[(Z, Pos), (X, Neg), (X, Neg)],
            FR => &[(Y, Pos), (Z, Pos), (Z, Pos)],
            BL => &[(Y, Pos), (Z, Neg), (Z, Neg)],
            DF => &[(X, Pos), (Z, Pos), (Z, Pos)],
            UB => &[(X, Pos), (Z, Neg), (Z, Neg)],
            UL => &[(Z, Pos), (Y, Pos), (Y, Pos)],
            DR => &[(Z, Pos), (Y, Neg), (Y, Neg)],
            BR => &[(Y, Pos), (X, Pos), (X, Pos)],
            FL => &[(Y, Pos), (X, Neg), (X, Neg)],

            UFR => &[(X, Pos), (Y, Pos)],
            DBL => &[(Y, Neg), (X, Neg)],
            UFL => &[(Z, Pos), (Y, Pos)],
            DBR => &[(X, Pos), (Y, Neg)], // (equivalent: z'x)
            DFR => &[(X, Pos), (Z, Pos)],
            UBL => &[(Y, Pos), (Z, Neg)], // (equivalent: z'y)
            UBR => &[(Y, Pos), (X, Pos)],
            DFL => &[(Z, Pos), (X, Neg)], // (equivalent: y'z)
        }
    }

    /// Returns the opposite twist direction
    pub const fn reverse(self) -> Self {
        use TwistDirection::*;

        match self {
            R => L,
            L => R,
            U => D,
            D => U,
            F => B,
            B => F,
            R2 => L2,
            L2 => R2,
            U2 => D2,
            D2 => U2,
            F2 => B2,
            B2 => F2,
            UF => DB,
            DB => UF,
            UR => DL,
            DL => UR,
            FR => BL,
            BL => FR,
            DF => UB,
            UB => DF,
            UL => DR,
            DR => UL,
            BR => FL,
            FL => BR,
            UFR => DBL,
            DBL => UFR,
            UFL => DBR,
            DBR => UFL,
            DFR => UBL,
            UBL => DFR,
            UBR => DFL,
            DFL => UBR,
        }
    }

    /// Returns half of the twist direction if possible
    pub const fn half(self) -> Option<Self> {
        use TwistDirection::*;

        match self {
            R2 => Some(R),
            L2 => Some(L),
            U2 => Some(U),
            D2 => Some(D),
            F2 => Some(F),
            B2 => Some(B),
            _ => None,
        }
    }

    /// Returns whether the twist direction is a dobule twist direction
    pub const fn is_double(self) -> bool {
        use TwistDirection::*;

        matches!(self, R2 | L2 | U2 | D2 | F2 | B2)
    }

    /// Returns the twist direction equivalent to performing this twist direction twice
    /// or `None` if the resulting twist direction is to do nothing
    pub const fn double(self) -> Option<Self> {
        use TwistDirection::*;

        match self {
            R => Some(R2),
            L => Some(L2),
            U => Some(U2),
            D => Some(D2),
            F => Some(F2),
            B => Some(B2),
            R2 | L2 | U2 | D2 | F2 | B2 | UF | DB | UR | DL | FR | BL | DF | UB | UL | DR | BR
            | FL => None,
            UFR | DBL | UFL | DBR | DFR | UBL | UBR | DFL => Some(self.reverse()),
        }
    }

    pub const fn from_signs_within_face(v: [i32; 3]) -> Option<Self> {
        use TwistDirection::*;

        match v {
            [1, 1, 1] => Some(UFR),
            [-1, 1, 1] => Some(UFL),
            [1, -1, 1] => Some(DFR),
            [-1, -1, 1] => Some(DFL),
            [1, 1, -1] => Some(UBR),
            [-1, 1, -1] => Some(UBL),
            [1, -1, -1] => Some(DBR),
            [-1, -1, -1] => Some(DBL),

            [1, 1, 0] => Some(UR),
            [-1, 1, 0] => Some(UL),
            [1, -1, 0] => Some(DR),
            [-1, -1, 0] => Some(DL),
            [1, 0, 1] => Some(FR),
            [-1, 0, 1] => Some(FL),
            [1, 0, -1] => Some(BR),
            [-1, 0, -1] => Some(BL),
            [0, 1, 1] => Some(UF),
            [0, -1, 1] => Some(DF),
            [0, 1, -1] => Some(UB),
            [0, -1, -1] => Some(DB),

            [1, 0, 0] => Some(R),
            [-1, 0, 0] => Some(L),
            [0, 1, 0] => Some(U),
            [0, -1, 0] => Some(D),
            [0, 0, 1] => Some(F),
            [0, 0, -1] => Some(B),

            _ => None,
        }
    }

    pub(crate) const fn signs_within_face(&self) -> [ZeroOrSign; 3] {
        use TwistDirection::*;
        use ZeroOrSign::*;

        let value = match self.half() {
            Some(val) => val,
            None => *self,
        };

        match value {
            UFR => [Pos, Pos, Pos],
            UFL => [Neg, Pos, Pos],
            DFR => [Pos, Neg, Pos],
            DFL => [Neg, Neg, Pos],
            UBR => [Pos, Pos, Neg],
            UBL => [Neg, Pos, Neg],
            DBR => [Pos, Neg, Neg],
            DBL => [Neg, Neg, Neg],

            UR => [Pos, Pos, Zero],
            UL => [Neg, Pos, Zero],
            DR => [Pos, Neg, Zero],
            DL => [Neg, Neg, Zero],
            FR => [Pos, Zero, Pos],
            FL => [Neg, Zero, Pos],
            BR => [Pos, Zero, Neg],
            BL => [Neg, Zero, Neg],
            UF => [Zero, Pos, Pos],
            DF => [Zero, Neg, Pos],
            UB => [Zero, Pos, Neg],
            DB => [Zero, Neg, Neg],

            R => [Pos, Zero, Zero],
            L => [Neg, Zero, Zero],
            U => [Zero, Pos, Zero],
            D => [Zero, Neg, Zero],
            F => [Zero, Zero, Pos],
            B => [Zero, Zero, Neg],

            _ => unsafe { std::hint::unreachable_unchecked() },
        }
    }
}

/// A sequence of consecutive twists
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwistSequence(pub Vec<Twist>);

impl TwistSequence {
    /// Returns the inverse of this twist sequence
    pub fn inverse(&self) -> Self {
        self.0.iter().rev().map(|twist| twist.inverse()).collect()
    }

    /// Moves all cube rotations to a minimal suffix of the sequence.
    ///
    /// When `ignore_final_cube_rotations` is `true`, the suffix is omitted.
    /// The resulting sequence then has the same effect up to a final
    /// reorientation of the entire cube.
    pub fn move_cube_rotations_to_end(&self, ignore_final_cube_rotations: bool) -> Self {
        let mut twists = Vec::with_capacity(self.0.len());
        let mut cube_rotations = Vec::new();

        for &twist in &self.0 {
            if twist.is_cube_rotation() {
                cube_rotations.push(twist);
            } else {
                twists.push(Self::move_past_cube_rotations(twist, &cube_rotations));
            }
        }

        if !ignore_final_cube_rotations {
            twists.extend(Self::minimize_cube_rotations(&cube_rotations));
        }

        Self(twists)
    }

    /// Rewrites the sequence using only `I`, `R`, `U`, and `F` face moves,
    /// followed by a minimal suffix of cube rotations.
    ///
    /// All face moves in the result grip [`Layer::This`]. When
    /// `ignore_final_cube_rotations` is `true`, the cube-rotation suffix is
    /// omitted, preserving the sequence only up to a final cube orientation.
    pub fn rewrite_to_iruf(&self, ignore_final_cube_rotations: bool) -> Self {
        let mut twists = Vec::with_capacity(self.0.len());
        let mut cube_rotations = Vec::new();

        for &twist in &self.0 {
            if twist.is_cube_rotation() {
                cube_rotations.push(twist);
                continue;
            }

            let twist = Self::move_past_cube_rotations(twist, &cube_rotations);
            let (face_twist, cube_rotation) = Self::rewrite_twist_to_iruf(twist);
            twists.push(face_twist);

            // The rewrite is `face_twist` followed by `cube_rotation`, so the
            // new rotation precedes the rotations already waiting at the end.
            if let Some(cube_rotation) = cube_rotation {
                cube_rotations.insert(0, cube_rotation);
            }
        }

        if !ignore_final_cube_rotations {
            twists.extend(Self::minimize_cube_rotations(&cube_rotations));
        }

        Self(twists)
    }

    fn move_past_cube_rotations(mut twist: Twist, cube_rotations: &[Twist]) -> Twist {
        for &cube_rotation in cube_rotations.iter().rev() {
            twist = twist
                .conjugate(cube_rotation.inverse())
                .expect("pending twists are cube rotations");
        }
        twist
    }

    fn rewrite_twist_to_iruf(twist: Twist) -> (Twist, Option<Twist>) {
        debug_assert!(!twist.is_cube_rotation());

        let active_face = match twist.layer {
            Layer::This => twist.face,
            Layer::Other => twist.face.opposite(),
            Layer::Both => unreachable!("cube rotations are handled separately"),
        };
        let canonical_face = if matches!(active_face, Face::I | Face::R | Face::U | Face::F) {
            active_face
        } else {
            active_face.opposite()
        };
        let canonical_layer = if active_face == canonical_face {
            Layer::This
        } else {
            Layer::Other
        };

        // Opposite faces use different local bases, so reversing a direction
        // is not sufficient in every case. Match the signed permutation
        // exactly to find the equivalent direction on the canonical face.
        let basis = Piece::new([Face::R, Face::U, Face::F, Face::O]);
        let transformed_basis = basis.twist(twist);
        let mut direction_index = 0;
        let direction = loop {
            let direction = TwistDirection::VARIANTS[direction_index];
            let candidate = Twist::new(canonical_face, direction, canonical_layer);
            if basis.twist(candidate).const_eq(&transformed_basis) {
                break direction;
            }

            direction_index += 1;
            if direction_index == TwistDirection::COUNT {
                unreachable!("every face twist has an equivalent canonical-face twist");
            }
        };

        if canonical_layer == Layer::This {
            return (
                Twist::new(canonical_face, direction, Layer::This),
                None,
            );
        }

        (
            Twist::new(canonical_face, direction.reverse(), Layer::This),
            Some(Twist::new(
                canonical_face,
                direction,
                Layer::Both,
            )),
        )
    }

    fn minimize_cube_rotations(cube_rotations: &[Twist]) -> Vec<Twist> {
        let basis = Piece::new([Face::R, Face::U, Face::F, Face::O]);
        let target = cube_rotations
            .iter()
            .fold(basis, |basis, &rotation| basis.twist(rotation));

        if target.const_eq(&basis) {
            return Vec::new();
        }

        let mut first_index = 0;
        while first_index < Twist::ALL_TWISTS.len() {
            let first = Twist::new(
                Twist::ALL_TWISTS[first_index].face,
                Twist::ALL_TWISTS[first_index].direction,
                Layer::Both,
            );
            let after_first = basis.twist(first);

            if after_first.const_eq(&target) {
                return vec![first];
            }

            first_index += 1;
        }

        first_index = 0;
        while first_index < Twist::ALL_TWISTS.len() {
            let first = Twist::new(
                Twist::ALL_TWISTS[first_index].face,
                Twist::ALL_TWISTS[first_index].direction,
                Layer::Both,
            );
            let after_first = basis.twist(first);

            let mut second_index = 0;
            while second_index < Twist::ALL_TWISTS.len() {
                let second = Twist::new(
                    Twist::ALL_TWISTS[second_index].face,
                    Twist::ALL_TWISTS[second_index].direction,
                    Layer::Both,
                );

                if after_first.twist(second).const_eq(&target) {
                    return vec![first, second];
                }

                second_index += 1;
            }
            first_index += 1;
        }

        // Every orientation-preserving signed permutation in four dimensions
        // is expressible using at most two of these cube rotations. Keep the
        // original suffix as a safe fallback if that invariant ever changes.
        cube_rotations.to_vec()
    }

    /// Returns the twist sequence as a string in the given notation
    pub fn to_notation(&self, notation: Notation) -> String {
        use itertools::Itertools;

        self.0
            .iter()
            .map(|twist| twist.to_notation(notation))
            .join(" ")
    }
}

impl std::str::FromStr for TwistSequence {
    type Err = ParseTwistError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let twists = s.split_whitespace();

        let mut result = Vec::new();

        for twist_string in twists {
            result.push(Twist::from_str(twist_string)?)
        }

        Ok(TwistSequence(result))
    }
}

impl std::ops::Deref for TwistSequence {
    type Target = [Twist];

    fn deref(&self) -> &Self::Target {
        self.0.deref()
    }
}

impl std::ops::DerefMut for TwistSequence {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.deref_mut()
    }
}

impl IntoIterator for TwistSequence {
    type IntoIter = <Vec<Twist> as IntoIterator>::IntoIter;
    type Item = Twist;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl FromIterator<Twist> for TwistSequence {
    fn from_iter<T: IntoIterator<Item = Twist>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use strum::IntoEnumIterator;

    #[test]
    fn test_twist_composition() {
        use crate::puzzle::Cube;

        let solved = Cube::SOLVED;

        for face in Face::iter().filter(|&f| f != Face::O) {
            assert_eq!(
                solved
                    .twist(Twist {
                        face,
                        direction: TwistDirection::R,
                        layer: Layer::This
                    })
                    .twist(Twist {
                        face,
                        direction: TwistDirection::U,
                        layer: Layer::This
                    }),
                solved.twist(Twist {
                    face,
                    direction: TwistDirection::UFR,
                    layer: Layer::This
                })
            );
        }
    }

    #[test]
    fn test_compose_cube_rot() {
        let basis = Piece::new([Face::R, Face::U, Face::F, Face::O]);

        for first_face in Face::iter() {
            for first_direction in TwistDirection::iter() {
                let first = Twist::new(first_face, first_direction, Layer::Both);

                for second_face in Face::iter() {
                    for second_direction in TwistDirection::iter() {
                        let second =
                            Twist::new(second_face, second_direction, Layer::Both);
                        let composed = first.compose_cube_rot(second);
                        let expected = basis.twist(first).twist(second);

                        if let Some(composed) = composed {
                            assert!(composed.is_cube_rotation());
                            assert!(
                                basis.twist(composed).const_eq(&expected),
                                "failed to compose {first:?} then {second:?}",
                            );
                        } else {
                            for candidate_face in Face::iter() {
                                for candidate_direction in TwistDirection::iter() {
                                    let candidate = Twist::new(
                                        candidate_face,
                                        candidate_direction,
                                        Layer::Both,
                                    );
                                    assert!(
                                        !basis.twist(candidate).const_eq(&expected),
                                        "{first:?} then {second:?} can be represented by \
                                         {candidate:?}",
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_compose_cube_rot_order() {
        const R: Twist = Twist::new(Face::R, TwistDirection::R, Layer::Both);
        const U: Twist = Twist::new(Face::R, TwistDirection::U, Layer::Both);
        const COMPOSED: Option<Twist> = R.compose_cube_rot(U);

        assert_eq!(
            COMPOSED,
            Some(Twist::new(
                Face::R,
                TwistDirection::UFR,
                Layer::Both,
            )),
        );
    }

    #[test]
    fn test_compose_cube_rot_rejects_invalid_compositions() {
        let rotation = Twist::new(Face::R, TwistDirection::U, Layer::Both);
        let face_twist = Twist::new(Face::F, TwistDirection::R, Layer::This);

        assert_eq!(rotation.compose_cube_rot(rotation.inverse()), None);
        assert_eq!(rotation.compose_cube_rot(face_twist), None);
        assert_eq!(face_twist.compose_cube_rot(rotation), None);
    }

    #[test]
    fn test_move_cube_rotations_to_end() {
        let sequence = TwistSequence(vec![
            Twist::new(Face::R, TwistDirection::UFR, Layer::Both),
            Twist::new(Face::L, TwistDirection::UF, Layer::This),
            Twist::new(Face::O, TwistDirection::DFR, Layer::Both),
            Twist::new(Face::B, TwistDirection::R2, Layer::Other),
            Twist::new(Face::U, TwistDirection::FL, Layer::This),
        ]);

        let rewritten = sequence.move_cube_rotations_to_end(false);
        let first_rotation = rewritten
            .iter()
            .position(Twist::is_cube_rotation)
            .unwrap_or(rewritten.len());

        assert!(rewritten[..first_rotation]
            .iter()
            .all(|twist| !twist.is_cube_rotation()));
        assert!(rewritten[first_rotation..]
            .iter()
            .all(Twist::is_cube_rotation));
        assert!(rewritten.len() - first_rotation <= 2);
        assert_eq!(
            Cube::SOLVED.twists(sequence.iter().copied()),
            Cube::SOLVED.twists(rewritten.iter().copied()),
        );

        let without_final_rotation = sequence.move_cube_rotations_to_end(true);
        assert!(without_final_rotation
            .iter()
            .all(|twist| !twist.is_cube_rotation()));
        assert_eq!(
            &without_final_rotation[..],
            &rewritten[..first_rotation],
        );
    }

    #[test]
    fn test_move_cube_rotations_to_end_minimizes_suffix() {
        let rotation = Twist::new(Face::R, TwistDirection::U, Layer::Both);
        let identity = TwistSequence(vec![rotation, rotation.inverse()]);
        assert!(identity.move_cube_rotations_to_end(false).is_empty());

        // These rotate two orthogonal planes and cannot be represented by one
        // Twist, but the two-move sequence is already minimal.
        let first = Twist::new(Face::R, TwistDirection::R, Layer::Both);
        let second = Twist::new(Face::U, TwistDirection::F, Layer::Both);
        assert_eq!(first.compose_cube_rot(second), None);

        let minimized = TwistSequence(vec![first, second]).move_cube_rotations_to_end(false);
        assert_eq!(minimized.len(), 2);
        assert_eq!(
            Cube::SOLVED.twist(first).twist(second),
            Cube::SOLVED.twists(minimized),
        );
    }

    #[test]
    fn test_rewrite_to_iruf_for_every_face_and_layer() {
        for face in Face::iter() {
            for direction in TwistDirection::iter() {
                for &layer in &[Layer::This, Layer::Other] {
                    let sequence = TwistSequence(vec![Twist::new(face, direction, layer)]);
                    let rewritten = sequence.rewrite_to_iruf(false);
                    let face_twist = rewritten[0];

                    assert!(matches!(
                        face_twist.face,
                        Face::I | Face::R | Face::U | Face::F
                    ));
                    assert_eq!(face_twist.layer, Layer::This);
                    assert!(rewritten[1..].iter().all(Twist::is_cube_rotation));
                    assert!(rewritten.len() <= 2);
                    assert_eq!(
                        Cube::SOLVED.twists(sequence.iter().copied()),
                        Cube::SOLVED.twists(rewritten.iter().copied()),
                        "failed to rewrite {face_twist:?} from {face:?}/{direction:?}/{layer:?}",
                    );

                    let without_final_rotation = sequence.rewrite_to_iruf(true);
                    assert_eq!(without_final_rotation.len(), 1);
                    assert!(matches!(
                        without_final_rotation[0].face,
                        Face::I | Face::R | Face::U | Face::F
                    ));
                    assert_eq!(without_final_rotation[0].layer, Layer::This);
                    assert_eq!(
                        &without_final_rotation[..],
                        &rewritten[..1],
                    );
                }
            }
        }
    }

    #[test]
    fn test_rewrite_to_iruf_with_interspersed_rotations() {
        let sequence = TwistSequence(vec![
            Twist::new(Face::O, TwistDirection::UFR, Layer::Both),
            Twist::new(Face::L, TwistDirection::UF, Layer::Other),
            Twist::new(Face::U, TwistDirection::DFR, Layer::Both),
            Twist::new(Face::O, TwistDirection::BR, Layer::This),
            Twist::new(Face::B, TwistDirection::R2, Layer::Other),
            Twist::new(Face::F, TwistDirection::UBL, Layer::Both),
        ]);
        let rewritten = sequence.rewrite_to_iruf(false);
        let first_rotation = rewritten
            .iter()
            .position(Twist::is_cube_rotation)
            .unwrap_or(rewritten.len());

        assert!(rewritten[..first_rotation].iter().all(|twist| {
            twist.layer == Layer::This
                && matches!(twist.face, Face::I | Face::R | Face::U | Face::F)
        }));
        assert!(rewritten[first_rotation..]
            .iter()
            .all(Twist::is_cube_rotation));
        assert!(rewritten.len() - first_rotation <= 2);
        assert_eq!(
            Cube::SOLVED.twists(sequence.iter().copied()),
            Cube::SOLVED.twists(rewritten.iter().copied()),
        );
    }

    #[test]
    fn test_twist_conjugation() {
        for face in Face::iter() {
            for direction in TwistDirection::iter() {
                for &layer in Layer::VARIANTS {
                    let twist = Twist::new(face, direction, layer);

                    for rotation_face in Face::iter() {
                        for rotation_direction in TwistDirection::iter() {
                            let rotation =
                                Twist::new(rotation_face, rotation_direction, Layer::Both);
                            let conjugated = twist.conjugate(rotation).unwrap();

                            assert_eq!(
                                Cube::SOLVED.twist(conjugated),
                                Cube::SOLVED
                                    .twist(rotation.inverse())
                                    .twist(twist)
                                    .twist(rotation),
                                "failed to conjugate {twist:?} by {rotation:?}",
                            );
                            assert_eq!(
                                conjugated.conjugate(rotation.inverse()),
                                Some(twist),
                                "conjugating {twist:?} by {rotation:?} did not round trip",
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_twist_conjugation_requires_cube_rotation() {
        let twist = Twist::new(Face::R, TwistDirection::U, Layer::This);
        let face_twist = Twist::new(Face::F, TwistDirection::R, Layer::This);

        assert_eq!(twist.conjugate(face_twist), None);
    }
}
