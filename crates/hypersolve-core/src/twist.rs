//! Physical twists of the puzzle: any cell, any layer, including whole-puzzle rotations.

use std::sync::LazyLock;

use crate::geometry::{Face, SignedPerm, Vec4, cell_rotation, position_vector};

/// Which layers of a cell's axis are turned.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Layer {
    /// The cell's own layer (`{1}`, the default).
    This,
    /// The opposite layer, turned as seen from this cell (`{2}`).
    Other,
    /// Both layers: a whole-puzzle rotation (`{1-2}`).
    Both,
}

/// How a cell twist is written: the direction it turns about and whether it is doubled.
///
/// `dir` is the sum of one, two or three neighbouring cell normals; it names a face,
/// edge or corner of the 3D cell, giving a 90°, 180° or 120° clockwise twist.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Direction {
    pub dir: Vec4,
    pub double: bool,
}

/// Axes in the order their faces are written after the twisted cell (Y, Z, X, W).
pub(crate) const PRINT_ORDER: [usize; 4] = [1, 2, 0, 3];

/// The 23 non-identity rotations of a cell, each with its preferred spelling.
///
/// Order: quarter turns, edge half turns, corner turns, then face half turns. This
/// order also defines the move indices of the solver's generators.
pub fn cell_twists(face: Face) -> &'static [(SignedPerm, Direction)] {
    static TABLE: LazyLock<Vec<Vec<(SignedPerm, Direction)>>> = LazyLock::new(|| {
        Face::ALL
            .into_iter()
            .map(|face| {
                let mut candidates: Vec<(SignedPerm, Direction)> = Vec::new();
                for i in 0..81 {
                    let mut j = i;
                    let dir: Vec4 = std::array::from_fn(|_| {
                        let x = (j % 3) as i8 - 1;
                        j /= 3;
                        x
                    });
                    let Some(rot) = cell_rotation(face, dir) else {
                        continue;
                    };
                    candidates.push((rot, Direction { dir, double: false }));
                    let twice = rot.compose(rot);
                    if twice != SignedPerm::IDENTITY {
                        candidates.push((twice, Direction { dir, double: true }));
                    }
                }
                candidates.sort_by_key(|(_, d)| {
                    let k: i8 = d.dir.iter().map(|x| x * x).sum();
                    let first = PRINT_ORDER
                        .iter()
                        .map(|&a| d.dir[a])
                        .find(|&x| x != 0)
                        .unwrap();
                    let printed: Vec<i8> = PRINT_ORDER.iter().map(|&a| -d.dir[a]).collect();
                    (d.double, k, first < 0, printed)
                });
                let mut seen = std::collections::HashSet::new();
                candidates.retain(|(rot, _)| seen.insert(*rot));
                assert_eq!(candidates.len(), 23);
                candidates
            })
            .collect()
    });
    &TABLE[face as usize]
}

/// A physical twist.
///
/// Twists are stored in a normal form so that equal twists compare equal: a `{2}`
/// twist becomes a twist of the opposite cell, and a whole-puzzle rotation is stored
/// on the first of R, U, F, O whose axis it fixes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Twist {
    face: Face,
    rot: SignedPerm,
    layer: Layer,
}

impl Twist {
    /// A twist of `face`'s cell (or the given layers) by `rot`.
    ///
    /// Returns `None` unless `rot` is a non-identity rotation fixing `face`'s normal.
    pub fn new(face: Face, rot: SignedPerm, layer: Layer) -> Option<Twist> {
        if !rot.is_rotation()
            || rot == SignedPerm::IDENTITY
            || rot.apply(face.vector()) != face.vector()
        {
            return None;
        }
        Some(match layer {
            Layer::This => Twist { face, rot, layer },
            Layer::Other => Twist {
                face: face.opposite(),
                rot,
                layer: Layer::This,
            },
            Layer::Both => {
                let face = [Face::R, Face::U, Face::F, Face::O]
                    .into_iter()
                    .find(|f| rot.apply(f.vector()) == f.vector())
                    .expect("rot fixes face's axis");
                Twist { face, rot, layer }
            }
        })
    }

    /// The twist written as `face` + `direction`.
    pub fn from_direction(face: Face, direction: Direction, layer: Layer) -> Option<Twist> {
        let mut rot = cell_rotation(face, direction.dir)?;
        if direction.double {
            rot = rot.compose(rot);
        }
        Twist::new(face, rot, layer)
    }

    pub fn face(&self) -> Face {
        self.face
    }

    pub fn rotation(&self) -> SignedPerm {
        self.rot
    }

    /// [`Layer::This`] or [`Layer::Both`]; `{2}` twists are normalized away.
    pub fn layer(&self) -> Layer {
        self.layer
    }

    pub fn is_rotation(&self) -> bool {
        self.layer == Layer::Both
    }

    /// The preferred spelling of this twist on its cell.
    pub fn direction(&self) -> Direction {
        self.direction_on(self.face)
    }

    /// The spelling of this twist's rotation as a twist of `face`'s cell (`face` must be
    /// on the same axis).
    pub(crate) fn direction_on(&self, face: Face) -> Direction {
        cell_twists(face)
            .iter()
            .find(|(rot, _)| *rot == self.rot)
            .expect("every cell rotation has a spelling")
            .1
    }

    /// The twist `s ∘ self ∘ s⁻¹`: the same twist seen through symmetry `s` (which
    /// may be a reflection, turning clockwise twists anticlockwise).
    pub fn conjugated(&self, s: SignedPerm) -> Twist {
        let face = Face::from_vector(s.apply(self.face.vector())).unwrap();
        Twist::new(face, s.compose(self.rot).compose(s.inverse()), self.layer).unwrap()
    }

    pub fn inverse(&self) -> Twist {
        Twist {
            rot: self.rot.inverse(),
            ..*self
        }
    }

    /// Whether the twist moves the piece at position `p` (always true for rotations).
    pub fn affects(&self, p: u8) -> bool {
        match self.layer {
            Layer::Both => true,
            _ => {
                let a = self.face.axis().index();
                position_vector(p)[a] == self.face.sign()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_layer_is_opposite_cell() {
        let r = cell_rotation(Face::R, Face::U.vector()).unwrap();
        let t = Twist::new(Face::R, r, Layer::Other).unwrap();
        assert_eq!(t.face(), Face::L);
        assert_eq!(t.layer(), Layer::This);
    }

    #[test]
    fn rejects_invalid() {
        // A corner twist of R fixes only the x axis.
        let r = cell_rotation(Face::R, [0, 1, 1, 1]).unwrap();
        assert!(Twist::new(Face::U, r, Layer::This).is_none());
        assert!(Twist::new(Face::R, SignedPerm::IDENTITY, Layer::This).is_none());
    }
}
