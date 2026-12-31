//! The twist gizmo: a translucent rhombicuboctahedron (a cube with flattened edges
//! and corners) drawn in the cell under the pointer, as in Hyperspeedcube.
//!
//! Its 26 faces are the 26 directions a cell can be twisted about, as written in
//! notation: 6 squares for the cell's faces (quarter turns), 12 rectangles for its
//! edges (half turns) and 8 triangles for its corners (third turns). Clicking one
//! twists the cell clockwise about it, as seen from that side; the other button
//! twists it back.

use eframe::egui::Pos2;
use hypersolve_core::{Face, Handle, SignedPerm, Twist};

use super::geometry::{Projector, V3, V4, contains, cross, dot, other_axes, sub};

/// The inset of the flattened edges and corners: square faces span `-A..A`.
const A: f32 = 0.42;

/// One face of the gizmo, as drawn.
#[derive(Clone, Debug)]
pub struct Element {
    pub handle: Handle,
    pub points: Vec<Pos2>,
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
    for handle in Handle::all(face) {
        let dir = handle.dir();
        let d = axes.map(|a| dir[a]);
        let Some(corners) = polygon(d)
            .into_iter()
            .map(|p| projector.camera_space(to_4d(p)))
            .collect::<Option<Vec<V3>>>()
        else {
            continue;
        };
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
        out.push(Element { handle, points });
    }
    out
}

/// The element under screen point `p`, if any.
pub fn pick(elements: &[Element], p: Pos2) -> Option<Handle> {
    let mut elements = elements.iter();
    elements.find(|e| contains(&e.points, p)).map(|e| e.handle)
}

/// Twists about `handle`: clockwise as seen from outside, or back if `inverse`; a face is
/// turned twice if `double`.
pub fn twist(handle: Handle, inverse: bool, double: bool) -> Twist {
    let times = if double && handle.order() == 4 { 2 } else { 1 };
    let twist = handle.twist(if inverse { -times } else { times });
    twist.expect("less than a whole turn")
}

/// The whole-puzzle rotation bringing the cell of `face` to the center (where I is
/// drawn), by a quarter turn through the W axis (a half turn for O); `None` for I.
pub fn recenter(face: Face) -> Option<Twist> {
    Twist::of_puzzle(SignedPerm::turning(face, Face::I))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::geometry::{Camera, Projection};
    use eframe::egui::{Rect, vec2};
    use hypersolve_core::Puzzle;
    use std::collections::HashSet;

    #[test]
    fn clicks_reach_every_twist_and_undo_each_other() {
        for face in Face::ALL {
            let mut reached = HashSet::new();
            for handle in Handle::all(face) {
                for double in [false, true] {
                    let t = twist(handle, false, double);
                    let back = twist(handle, true, double);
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
            assert_eq!(t.rotation().face(face), Face::I, "{face:?}");
            // As a whole-puzzle rotation, it leaves a solved puzzle solved.
            let mut o = Puzzle::SOLVED;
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
                assert_eq!(pick(&els, c), Some(e.handle), "{:?}", e.handle);
            }
        }
    }
}
