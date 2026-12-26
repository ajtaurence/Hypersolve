//! The twist gizmo: a translucent rhombicuboctahedron (a cube with flattened edges
//! and corners) drawn in the cell under the pointer, as in Hyperspeedcube.
//!
//! Its 26 faces are the 26 directions a cell can be twisted about, as written in
//! notation: 6 squares for the cell's faces (quarter turns), 12 rectangles for its
//! edges (half turns) and 8 triangles for its corners (third turns). Clicking one
//! twists the cell clockwise about it, as seen from that side; the other button
//! twists it back.

use eframe::egui::Pos2;
use hypersolve_core::geometry::{Vec4, cell_rotation};
use hypersolve_core::{Face, Layer, SignedPerm, Twist};

use super::geometry::{Projector, V3, V4, cross, dot, other_axes};

/// The inset of the flattened edges and corners: square faces span `-A..A`.
const A: f32 = 0.42;

/// One face of the gizmo, as drawn.
#[derive(Clone, Debug)]
pub struct Element {
    /// The twist direction: a sum of one, two or three neighboring cell normals.
    pub dir: Vec4,
    pub points: Vec<Pos2>,
}

/// The 26 directions of a cell of `face`: every vector of -1, 0, 1 that is 0 on its
/// axis, except 0.
pub fn directions(face: Face) -> Vec<Vec4> {
    let axes = other_axes(face.axis().index());
    let mut out = Vec::with_capacity(26);
    for i in 0..27 {
        let d = [i % 3, i / 3 % 3, i / 9].map(|x| x as i8 - 1);
        if d != [0, 0, 0] {
            let mut v = [0; 4];
            for (k, &a) in axes.iter().enumerate() {
                v[a] = d[k];
            }
            out.push(v);
        }
    }
    out
}

/// The corners of the gizmo face for direction `d` (components on the three other
/// axes), on a gizmo of half-width 1 centerd at the origin.
fn polygon(d: [i8; 3]) -> Vec<V3> {
    let nonzero: Vec<usize> = (0..3).filter(|&i| d[i] != 0).collect();
    let s = |i: usize| f32::from(d[i]);
    let at = |pairs: [(usize, f32); 3]| {
        let mut v = [0.0; 3];
        for (i, x) in pairs {
            v[i] = x;
        }
        v
    };
    match nonzero[..] {
        [i] => {
            let (j, l) = ((i + 1) % 3, (i + 2) % 3);
            [(A, A), (A, -A), (-A, -A), (-A, A)]
                .map(|(x, y)| at([(i, s(i)), (j, x), (l, y)]))
                .to_vec()
        }
        [i, j] => {
            let l = 3 - i - j;
            vec![
                at([(i, s(i)), (j, s(j) * A), (l, A)]),
                at([(i, s(i)), (j, s(j) * A), (l, -A)]),
                at([(i, s(i) * A), (j, s(j)), (l, -A)]),
                at([(i, s(i) * A), (j, s(j)), (l, A)]),
            ]
        }
        _ => vec![
            [s(0), s(1) * A, s(2) * A],
            [s(0) * A, s(1), s(2) * A],
            [s(0) * A, s(1) * A, s(2)],
        ],
    }
}

/// The gizmo faces of the cell of `face` that face the camera, with the gizmo
/// `size` times the cell's half-width (`cell_scale`).
pub fn elements(face: Face, projector: &Projector, cell_scale: f32, size: f32) -> Vec<Element> {
    let axis = face.axis().index();
    let axes = other_axes(axis);
    let to_4d = |p: V3| -> V4 {
        let mut v = [0.0; 4];
        v[axis] = f32::from(face.sign());
        for (k, &a) in axes.iter().enumerate() {
            v[a] = p[k] * cell_scale * size;
        }
        v
    };
    let Some(center) = projector.camera_space(to_4d([0.0; 3])) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dir in directions(face) {
        let d = axes.map(|a| dir[a]);
        let Some(corners) = polygon(d)
            .into_iter()
            .map(|p| projector.camera_space(to_4d(p)))
            .collect::<Option<Vec<V3>>>()
        else {
            continue;
        };
        let sub = |a: V3, b: V3| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let mut n = cross(sub(corners[1], corners[0]), sub(corners[2], corners[0]));
        if dot(n, sub(corners[0], center)) < 0.0 {
            n = n.map(|x| -x);
        }
        if dot(n, sub(projector.eye, corners[0])) <= 0.0 {
            continue;
        }
        let Some(points) = corners
            .iter()
            .map(|&c| projector.screen(c))
            .collect::<Option<Vec<Pos2>>>()
        else {
            continue;
        };
        out.push(Element { dir, points });
    }
    out
}

/// The element under screen point `p`, if any.
pub fn pick(elements: &[Element], p: Pos2) -> Option<Vec4> {
    elements
        .iter()
        .find(|e| {
            let n = e.points.len();
            let side = |i: usize| {
                let (a, b) = (e.points[i], e.points[(i + 1) % n]);
                (b - a).x * (p - a).y - (b - a).y * (p - a).x
            };
            (0..n).all(|i| side(i) >= 0.0) || (0..n).all(|i| side(i) <= 0.0)
        })
        .map(|e| e.dir)
}

/// The twist of `layer` of `face` about `dir`: clockwise as seen from that side,
/// or back if `inverse`; a face direction is turned twice if `double`.
pub fn twist(face: Face, dir: Vec4, layer: Layer, inverse: bool, double: bool) -> Option<Twist> {
    let mut rot = cell_rotation(face, dir)?;
    let is_face = dir.iter().filter(|&&x| x != 0).count() == 1;
    if double && is_face {
        rot = rot.compose(rot);
    }
    if inverse {
        rot = rot.inverse();
    }
    Twist::new(face, rot, layer)
}

/// The whole-puzzle rotation bringing the cell of `face` to the center (where I is
/// drawn), by a quarter turn through the W axis (a half turn for O); `None` for I.
pub fn recenter(face: Face) -> Option<Twist> {
    let w = 3;
    let a = face.axis().index();
    let mut images: [Vec4; 4] = std::array::from_fn(|i| {
        let mut e = [0; 4];
        e[i] = 1;
        e
    });
    let fixed = match face {
        Face::I => return None,
        Face::O => {
            // Half turn in the x–w plane.
            images[0] = [-1, 0, 0, 0];
            images[w] = [0, 0, 0, -1];
            1
        }
        _ => {
            // A quarter turn in the a–w plane taking the cell's normal to -w (I's)
            // and -w to the opposite normal, keeping it a rotation.
            let s = face.sign();
            images[a] = [0, 0, 0, -s];
            let mut back = [0; 4];
            back[a] = s;
            images[w] = back;
            (0..3).find(|&b| b != a).unwrap()
        }
    };
    let rot = SignedPerm::from_images(images)?;
    Twist::new(
        Face::from_axis(hypersolve_core::geometry::Axis::ALL[fixed], true),
        rot,
        Layer::Both,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::geometry::{Camera, Projection};
    use eframe::egui::{Rect, vec2};
    use hypersolve_core::oracle::Oracle;
    use std::collections::HashSet;

    #[test]
    fn clicks_reach_every_twist_and_undo_each_other() {
        for face in Face::ALL {
            let mut reached = HashSet::new();
            for dir in directions(face) {
                for double in [false, true] {
                    let t = twist(face, dir, Layer::This, false, double).unwrap();
                    let back = twist(face, dir, Layer::This, true, double).unwrap();
                    assert_eq!(back, t.inverse());
                    reached.insert(t.rotation());
                }
            }
            assert_eq!(reached.len(), 23, "{face:?}");
        }
    }

    #[test]
    fn recentering_brings_the_cell_to_the_middle() {
        for face in Face::ALL {
            let Some(t) = recenter(face) else {
                assert_eq!(face, Face::I);
                continue;
            };
            assert!(t.is_rotation());
            assert_eq!(
                t.rotation().apply(face.vector()),
                Face::I.vector(),
                "{face:?}"
            );
            // As a whole-puzzle rotation, it leaves a solved puzzle solved.
            let mut o = Oracle::SOLVED;
            o.twist(t);
            assert!(o.is_solved());
        }
    }

    #[test]
    fn each_visible_element_picks_itself() {
        let rect = Rect::from_center_size(Pos2::ZERO, vec2(600.0, 600.0));
        let proj = Projection::default();
        let projector = Projector::new(&Camera::default(), &proj, rect);
        for face in Face::ALL.into_iter().filter(|&f| f != Face::O) {
            let els = elements(face, &projector, proj.cell_scale, 0.8);
            // A convex solid shows at least 3 and at most half-ish of its faces.
            assert!((3..=17).contains(&els.len()), "{face:?}: {}", els.len());
            for e in &els {
                let n = e.points.len() as f32;
                let c = e.points.iter().fold(Pos2::ZERO, |a, p| a + p.to_vec2() / n);
                assert_eq!(pick(&els, c), Some(e.dir), "{face:?} {:?}", e.dir);
            }
        }
    }
}
