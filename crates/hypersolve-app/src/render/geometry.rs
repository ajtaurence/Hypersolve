//! The puzzle as polygons: 64 stickers in 4-space, projected to the screen.
//!
//! Every sticker is built where it sits on the solved puzzle, then moved by its
//! piece's rotation from the [`Oracle`], so colors never need looking up: a
//! sticker keeps its home cell's color wherever it goes. An animated twist rotates
//! the moving pieces a fraction of the way first.
//!
//! The view is the usual one for 4D puzzles:
//! 1. each cell is a 3D cube of 2 × 2 × 2 stickers; stickers and cells are shrunk
//!    so the gaps show;
//! 2. a perspective projection from a 4D camera beyond the O cell (+W): I is the
//!    small cube in the middle, the six side cells surround it, and O, which would
//!    enclose everything, is hidden;
//! 3. a 3D rotation from the camera, then a 3D perspective projection;
//! 4. the faces of each sticker facing the camera are sorted far to near.

use eframe::egui::{Color32, Pos2, Rect, Vec2, pos2};
use hypersolve_core::geometry::{N_POSITIONS, position_vector};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{N_STICKERS, Painting, sticker};
use hypersolve_core::{Face, Layer, SignedPerm, Twist};
use serde::{Deserialize, Serialize};

pub type V3 = [f32; 3];
pub type V4 = [f32; 4];
pub type M4 = [[f32; 4]; 4];

/// Default cell colors, by [`Face`] (Hyperspeedcube's scheme).
pub const COLORS: [Color32; 8] = [
    Color32::from_rgb(0xe8, 0x2e, 0x2e), // R red
    Color32::from_rgb(0xff, 0x8c, 0x1a), // L orange
    Color32::from_rgb(0xf2, 0xf2, 0xf2), // U white
    Color32::from_rgb(0xff, 0xe0, 0x1a), // D yellow
    Color32::from_rgb(0x2e, 0xb8, 0x4a), // F green
    Color32::from_rgb(0x2e, 0x6b, 0xe8), // B blue
    Color32::from_rgb(0xf0, 0x7e, 0xc8), // O pink
    Color32::from_rgb(0x9a, 0x4d, 0xe0), // I purple
];

/// Where the puzzle is seen from (changed by dragging and scrolling).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    /// How the puzzle is turned in front of the camera. Any way up: no axis is
    /// special, so there are no poles to get stuck at.
    pub orbit: Quat,
    /// Screen scale relative to fitting the view.
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        // A little from the right and above.
        let (yaw, pitch) = (-0.6, 0.5);
        Camera {
            orbit: Quat::turn([1.0, 0.0, 0.0], pitch).after(Quat::turn([0.0, 1.0, 0.0], yaw)),
            zoom: 1.0,
        }
    }
}

impl Camera {
    /// Turns the puzzle under the pointer as it drags by `delta` points, by `speed`
    /// radians a point: about the axis in the screen that the pointer rolls it around.
    pub fn drag(&mut self, delta: Vec2, speed: f32) {
        let points = delta.length();
        if points > 0.0 {
            // The screen's y points down, and the camera's up.
            let axis = [delta.y / points, delta.x / points, 0.0];
            self.orbit = Quat::turn(axis, points * speed)
                .after(self.orbit)
                .normalized();
        }
    }
}

/// A rotation of 3-space, as a unit quaternion.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quat {
    re: f32,
    im: V3,
}

impl Quat {
    /// The turn by `angle` radians about the unit vector `axis`.
    pub fn turn(axis: V3, angle: f32) -> Quat {
        let (s, c) = (angle / 2.0).sin_cos();
        Quat {
            re: c,
            im: axis.map(|x| x * s),
        }
    }

    /// `first`, then this one.
    pub fn after(self, first: Quat) -> Quat {
        let (a, b) = (self, first);
        let cross = cross(a.im, b.im);
        Quat {
            re: a.re * b.re - dot(a.im, b.im),
            im: std::array::from_fn(|i| a.re * b.im[i] + b.re * a.im[i] + cross[i]),
        }
    }

    pub fn inverse(self) -> Quat {
        Quat {
            re: self.re,
            im: self.im.map(|x| -x),
        }
    }

    /// Takes out what rounding adds up to over many turns.
    fn normalized(self) -> Quat {
        let n = (self.re * self.re + dot(self.im, self.im)).sqrt();
        Quat {
            re: self.re / n,
            im: self.im.map(|x| x / n),
        }
    }

    /// Where the rotation takes each axis.
    pub fn columns(self) -> [V3; 3] {
        let Quat { re, im } = self;
        std::array::from_fn(|c| {
            let mut e = [0.0; 3];
            e[c] = 1.0;
            let cross = cross(im, e);
            std::array::from_fn(|r| {
                2.0 * (im[c] * im[r] + re * cross[r]) + (2.0 * re * re - 1.0) * e[r]
            })
        })
    }
}

/// How the puzzle is shaped and projected (the View tab's settings).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Projection {
    /// Field of view of the 4D camera, degrees: more makes the I cell smaller and the
    /// side cells deeper.
    pub fov_4d: f32,
    /// Field of view of the 3D camera, degrees (0 is orthographic).
    pub fov_3d: f32,
    /// Cell size, as a fraction of the space between cells.
    pub cell_scale: f32,
    /// Sticker size, as a fraction of its slot.
    pub sticker_scale: f32,
}

impl Default for Projection {
    fn default() -> Self {
        // Close to Hyperspeedcube's default 4D view: 60° in 4D, orthographic in 3D.
        Projection {
            fov_4d: 60.0,
            fov_3d: 0.0,
            cell_scale: 0.6,
            sticker_scale: 0.7,
        }
    }
}

impl Projection {
    /// Half the 3D field of view in radians; 0° is drawn as nearly orthographic.
    fn half_fov_3d(&self) -> f32 {
        (self.fov_3d.clamp(0.1, 150.0).to_radians() / 2.0).min(1.3)
    }

    /// Distance of the 4D camera from the center, beyond the O cell (at w = 1). The
    /// 4D perspective divides by `1 + (1 - w)·tan(fov/2)`, as Hyperspeedcube does.
    fn w_distance(&self) -> f32 {
        1.0 + 1.0 / (self.fov_4d.clamp(1.0, 170.0).to_radians() / 2.0).tan()
    }

    /// The 4D perspective of a point: its 3D image, or `None` if it is too near or
    /// behind the 4D camera to draw.
    fn project_4d(&self, [x, y, z, w]: V4) -> Option<V3> {
        let d = self.w_distance();
        let gap = d - w;
        (gap > 0.05 * (d - 1.0)).then(|| {
            let f = (d - 1.0) / gap;
            [x * f, y * f, z * f]
        })
    }
}

/// How the puzzle is lit and outlined (the View tab's settings).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    /// Cell colors, by [`Face`].
    pub colors: [Color32; 8],
    /// Brightness of faces turned away from the light (0..1).
    pub ambient: f32,
    /// Direction of the light, degrees: rotation about the vertical, then elevation.
    pub light_yaw: f32,
    pub light_pitch: f32,
    /// Outline width in points (0 for none).
    pub outline_width: f32,
    /// Outline opacity (0..1).
    pub outline_opacity: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            colors: COLORS,
            ambient: 0.55,
            light_yaw: -25.0,
            light_pitch: 35.0,
            outline_width: 1.0,
            outline_opacity: 0.55,
        }
    }
}

impl Style {
    /// The unit direction towards the light, in camera space.
    fn light(&self) -> V3 {
        let (sy, cy) = self.light_yaw.to_radians().sin_cos();
        let (sp, cp) = self.light_pitch.to_radians().sin_cos();
        [sy * cp, sp, cy * cp]
    }
}

/// A sticker: the piece it is on (by home position) and its home cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StickerId {
    pub piece: u8,
    pub home: Face,
}

/// One face of a sticker, ready to fill.
#[derive(Clone, Debug)]
pub struct Quad {
    pub points: [Pos2; 4],
    pub fill: Color32,
    /// The face's plane in camera space, as (outward normal, point).
    #[cfg_attr(not(test), allow(dead_code, reason = "used by the depth-buffer test"))]
    pub plane: (V3, V3),
    pub sticker: StickerId,
}

/// The matrix of a signed permutation (column `i` is the image of `e_i`).
pub fn matrix(s: SignedPerm) -> M4 {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| match s.image(c) {
            (i, sign) if i == r => f32::from(sign),
            _ => 0.0,
        })
    })
}

pub fn mul(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

pub fn apply(m: &M4, v: V4) -> V4 {
    std::array::from_fn(|r| (0..4).map(|k| m[r][k] * v[k]).sum())
}

pub const IDENTITY: M4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The rotation a fraction `t` of the way along `rot`, which must fix axis `fixed`:
/// it turns about one axis of the other three, so it is interpolated by angle.
pub fn partial_rotation(rot: SignedPerm, fixed: usize, t: f32) -> M4 {
    rotation_power(&matrix(rot), fixed, t)
}

/// The rotation `m` (fixing axis `fixed`) scaled to `t` times its angle, about the
/// same axis.
pub fn rotation_power(m: &M4, fixed: usize, t: f32) -> M4 {
    let axes = other_axes(fixed);
    let r: [[f32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| m[axes[i]][axes[j]]));
    let trace = r[0][0] + r[1][1] + r[2][2];
    let angle = ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos();
    if angle < 1e-4 {
        return IDENTITY;
    }
    let skew = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
    let axis: V3 = if dot(skew, skew) < 1e-6 {
        // Half turn: the axis is the column of (R + I)/2 with the largest diagonal.
        let k = (0..3).max_by(|&a, &b| r[a][a].total_cmp(&r[b][b])).unwrap();
        let col: V3 = std::array::from_fn(|i| (r[i][k] + if i == k { 1.0 } else { 0.0 }) / 2.0);
        normalize(col)
    } else {
        normalize(skew)
    };
    axis_rotation(fixed, axis, angle * t)
}

/// The three axes other than `fixed`, in order.
pub fn other_axes(fixed: usize) -> [usize; 3] {
    let mut out = [0; 3];
    let mut k = 0;
    for a in 0..4 {
        if a != fixed {
            out[k] = a;
            k += 1;
        }
    }
    out
}

/// The rotation by `angle` about the unit `axis` of the 3-space orthogonal to axis
/// `fixed` (components in the order of [`other_axes`]), by Rodrigues' formula.
pub fn axis_rotation(fixed: usize, axis: V3, angle: f32) -> M4 {
    let axes = other_axes(fixed);
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let k = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]];
    let mut out = IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            let k2: f32 = (0..3).map(|m| k[i][m] * k[m][j]).sum();
            let id = if i == j { 1.0 } else { 0.0 };
            out[axes[i]][axes[j]] = id + s * k[i][j] + (1.0 - c) * k2;
        }
    }
    out
}

pub fn normalize(v: V3) -> V3 {
    let n = dot(v, v).sqrt();
    v.map(|x| x / n)
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The 8 corners of a sticker on the solved puzzle: piece at home position `piece`,
/// on the cell of `axis`. Corner `i` has bit `k` set on the high side of the `k`th
/// other axis.
pub fn solved_sticker(piece: u8, axis: usize, proj: &Projection) -> [V4; 8] {
    let p = position_vector(piece).map(f32::from);
    let others: Vec<usize> = (0..4).filter(|&a| a != axis).collect();
    let half = 0.5 * proj.sticker_scale;
    std::array::from_fn(|i| {
        let mut v = [0.0; 4];
        v[axis] = p[axis];
        for (k, &b) in others.iter().enumerate() {
            let side = if i >> k & 1 == 1 { half } else { -half };
            // The slot spans 0..p[b]; the cell is shrunk towards its center.
            v[b] = proj.cell_scale * (0.5 * p[b] + side);
        }
        v
    })
}

/// The faces of a hexahedron by corner index (see [`solved_sticker`]), in cycle order.
const FACES: [[usize; 4]; 6] = [
    [0, 2, 6, 4],
    [1, 3, 7, 5],
    [0, 1, 5, 4],
    [2, 3, 7, 6],
    [0, 1, 3, 2],
    [4, 5, 7, 6],
];

/// The edges of a hexahedron by corner index: corners differing in one bit.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// A layer turning: the pieces on `face`'s side (or all of them, for
/// [`Layer::Both`]) are drawn turned by `rotation`, on top of their rotations.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub face: Face,
    pub layer: Layer,
    pub rotation: M4,
}

impl Motion {
    /// `twist`, `progress` of the way through (0..1).
    pub fn of_twist(twist: Twist, progress: f32) -> Motion {
        Motion {
            face: twist.face(),
            layer: twist.layer(),
            rotation: partial_rotation(twist.rotation(), twist.face().axis().index(), progress),
        }
    }

    /// Whether the piece at position `p` turns.
    pub fn moves(&self, p: u8) -> bool {
        layer_moves(self.face, self.layer, p)
    }
}

/// Whether turning `layer` of `face` moves the piece at position `p`.
pub fn layer_moves(face: Face, layer: Layer, p: u8) -> bool {
    let on_face = position_vector(p)[face.axis().index()] == face.sign();
    match layer {
        Layer::This => on_face,
        Layer::Other => !on_face,
        Layer::Both => true,
    }
}

/// Whether a sticker with outward normal `normal` (in 4-space) is drawn: stickers
/// on, or mostly turned towards, the O cell are hidden.
fn visible(normal: V4) -> bool {
    normal[3] < 0.7
}

/// The radius of the smallest sphere about the center holding the 4D projection of
/// every drawn sticker slot. Slots don't depend on the state, so this fits the view
/// for any state and camera angle.
fn fit_radius(proj: &Projection) -> f32 {
    let mut r: f32 = 0.0;
    for piece in 0..N_POSITIONS as u8 {
        let home = position_vector(piece);
        for axis in 0..4 {
            if !visible(std::array::from_fn(|i| {
                if i == axis { f32::from(home[i]) } else { 0.0 }
            })) {
                continue;
            }
            for v in solved_sticker(piece, axis, proj) {
                if let Some(p) = proj.project_4d(v) {
                    r = r.max(dot(p, p).sqrt());
                }
            }
        }
    }
    r.max(1e-3)
}

/// A sticker in camera space (the eye on +z), with its faces towards the eye.
struct Solid {
    id: StickerId,
    corners: [V3; 8],
    center: V3,
    /// Outward face planes as (normal, point on the face).
    planes: [(V3, V3); 6],
    quads: Vec<([Pos2; 4], Color32, (V3, V3))>,
    min: Pos2,
    max: Pos2,
}

impl Solid {
    /// Whether every corner of `other` is on the outer side of one of this solid's
    /// face planes; if so, whether that is the side the eye is on.
    fn separates(&self, other: &Solid, eye: V3) -> Option<bool> {
        let eps = 1e-5;
        self.planes.iter().find_map(|&(n, c)| {
            other
                .corners
                .iter()
                .all(|&v| dot(n, sub(v, c)) >= -eps)
                .then(|| dot(n, sub(eye, c)) > 0.0)
        })
    }

    /// Whether `self` hides part of `other` (rather than the reverse), for two solids
    /// that overlap on screen.
    ///
    /// Convex solids that don't meet have a separating plane, and the eye's side of
    /// it says which is nearer. One with a face of either solid is tried first;
    /// otherwise the separating axis theorem says one of the cross products of an
    /// edge of each is the normal of such a plane (a twisting layer is split from
    /// the rest this way, by a plane through the center). Solids that do meet, which
    /// only extreme settings cause, are ordered by their centers.
    fn in_front_of(&self, other: &Solid, eye: V3) -> bool {
        if let Some(eye_with_other) = self.separates(other, eye) {
            return !eye_with_other;
        }
        if let Some(eye_with_self) = other.separates(self, eye) {
            return eye_with_self;
        }
        let span = |s: &Solid, n: V3| {
            s.corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &c| {
                let x = dot(n, c);
                (lo.min(x), hi.max(x))
            })
        };
        for (a0, a1) in EDGES {
            let ea = sub(self.corners[a1], self.corners[a0]);
            for (b0, b1) in EDGES {
                let n = cross(ea, sub(other.corners[b1], other.corners[b0]));
                if dot(n, n) < 1e-12 {
                    continue;
                }
                let (lo_a, hi_a) = span(self, n);
                let (lo_b, hi_b) = span(other, n);
                let e = dot(n, eye);
                if hi_a <= lo_b {
                    // `other` is on the high side: it is in front if the eye is too.
                    return e < (hi_a + lo_b) / 2.0;
                }
                if hi_b <= lo_a {
                    return e > (hi_b + lo_a) / 2.0;
                }
            }
        }
        let d = |c: V3| dot(sub(c, eye), sub(c, eye));
        d(self.center) < d(other.center)
    }

    /// Whether the two solids' drawn faces overlap on screen by more than a sliver.
    /// Ordering pairs that only come close would add constraints that can form
    /// false cycles (stickers in a ring around I).
    fn overlaps(&self, other: &Solid) -> bool {
        let boxes = self.min.x < other.max.x
            && other.min.x < self.max.x
            && self.min.y < other.max.y
            && other.min.y < self.max.y;
        boxes
            && self
                .quads
                .iter()
                .any(|(a, ..)| other.quads.iter().any(|(b, ..)| convex_overlap(a, b, 0.5)))
    }
}

/// Whether two convex screen polygons overlap by more than `margin` pixels along
/// every edge normal (the separating axis theorem in 2D).
fn convex_overlap(a: &[Pos2; 4], b: &[Pos2; 4], margin: f32) -> bool {
    [a, b].into_iter().all(|p| {
        (0..4).all(|i| {
            let e = p[(i + 1) % 4] - p[i];
            let len = e.length();
            if len < 1e-6 {
                return true;
            }
            let n = eframe::egui::vec2(-e.y, e.x) / len;
            let span = |q: &[Pos2; 4]| {
                q.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| {
                    let x = n.dot(v.to_vec2());
                    (lo.min(x), hi.max(x))
                })
            };
            let (lo_a, hi_a) = span(a);
            let (lo_b, hi_b) = span(b);
            hi_a.min(hi_b) - lo_a.max(lo_b) > margin
        })
    })
}

#[cfg(test)]
thread_local! {
    /// Cycles broken while ordering, for tests.
    static CYCLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Twice the signed area of a screen polygon.
fn signed_area(p: &[Pos2; 4]) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            a.x * b.y - b.x * a.y
        })
        .sum()
}

/// Maps points of 4-space to camera space and the screen, for one view.
#[derive(Clone, Copy, Debug)]
pub struct Projector {
    proj: Projection,
    radius: f32,
    /// Where the camera's orbit takes each axis.
    orbit: [V3; 3],
    half_fov: f32,
    /// The eye, on +z in camera space.
    pub eye: V3,
    half_size: f32,
    center: Pos2,
}

impl Projector {
    pub fn new(camera: &Camera, proj: &Projection, rect: Rect) -> Projector {
        let half_fov = proj.half_fov_3d();
        Projector {
            proj: *proj,
            radius: fit_radius(proj),
            orbit: camera.orbit.columns(),
            half_fov,
            // Where the unit sphere (the fitted puzzle) just fills the view.
            eye: [0.0, 0.0, 1.0 / half_fov.sin()],
            half_size: 0.5 * rect.width().min(rect.height()) * camera.zoom,
            center: rect.center(),
        }
    }

    /// A point of 4-space in camera space (scaled so the puzzle fits a unit sphere).
    pub fn camera_space(&self, v: V4) -> Option<V3> {
        let [x, y, z] = self.proj.project_4d(v)?.map(|c| c / self.radius);
        let [a, b, c] = self.orbit;
        Some(std::array::from_fn(|i| x * a[i] + y * b[i] + z * c[i]))
    }

    /// A camera-space point on the screen.
    pub fn screen(&self, [x, y, z]: V3) -> Option<Pos2> {
        let depth = self.eye[2] - z;
        (depth > 0.05).then(|| {
            let k = self.half_size / (depth * self.half_fov.tan());
            pos2(self.center.x + x * k, self.center.y - y * k)
        })
    }

    /// The ray through a screen point, as (origin, direction), in camera space.
    #[cfg(test)]
    pub fn ray(&self, p: Pos2) -> (V3, V3) {
        let t = self.half_fov.tan() / self.half_size;
        (
            self.eye,
            [(p.x - self.center.x) * t, -(p.y - self.center.y) * t, -1.0],
        )
    }
}

/// Colors in place of a solved puzzle's.
#[derive(Clone, Debug)]
pub struct Look {
    pub painting: Painting,
    /// Those to show pale, since they aren't painted.
    pub pale: [bool; N_STICKERS],
}

impl Look {
    pub fn painted(painting: Painting) -> Look {
        Look {
            painting,
            pale: [false; N_STICKERS],
        }
    }
}

/// A color that isn't painted: halfway to that of a blank sticker.
pub fn pale(c: Color32) -> Color32 {
    let mix = |x: u8, blank: u8| x.midpoint(blank);
    Color32::from_rgb(
        mix(c.r(), BLANK.r()),
        mix(c.g(), BLANK.g()),
        mix(c.b(), BLANK.b()),
    )
}

/// The color of an unpainted sticker.
pub const BLANK: Color32 = Color32::from_gray(70);

/// Every visible sticker face of `oracle` (with `motion` applied), in the order to
/// paint them, in `rect`. A solved puzzle has the colors of `look`, if there is one.
pub fn project(
    oracle: &Oracle,
    motion: Option<Motion>,
    camera: &Camera,
    proj: &Projection,
    style: &Style,
    rect: Rect,
    look: Option<&Look>,
) -> Vec<Quad> {
    let color = |id: StickerId| {
        let Some(look) = look else {
            return style.colors[id.home as usize];
        };
        let i = sticker(id.piece, id.home.axis() as usize);
        match look.painting[i].map(|c| style.colors[c as usize]) {
            Some(c) if look.pale[i] => pale(c),
            Some(c) => c,
            None => BLANK,
        }
    };
    project_with(oracle, motion, camera, proj, style, rect, &color)
}

/// [`project`], with each sticker's color (before shading) given by `color`.
pub fn project_with(
    oracle: &Oracle,
    motion: Option<Motion>,
    camera: &Camera,
    proj: &Projection,
    style: &Style,
    rect: Rect,
    color: &dyn Fn(StickerId) -> Color32,
) -> Vec<Quad> {
    let projector = Projector::new(camera, proj, rect);
    let eye = projector.eye;
    let light = style.light();

    let mut solids: Vec<Solid> = Vec::with_capacity(64);
    for piece in 0..N_POSITIONS as u8 {
        let mut m = matrix(oracle.pieces[piece as usize]);
        if let Some(motion) = motion
            && motion.moves(oracle.position_of(piece))
        {
            m = mul(&motion.rotation, &m);
        }
        let home = position_vector(piece);
        for axis in 0..4 {
            let home_normal: V4 =
                std::array::from_fn(|i| if i == axis { f32::from(home[i]) } else { 0.0 });
            if !visible(apply(&m, home_normal)) {
                continue;
            }
            let Some(corners) = solved_sticker(piece, axis, proj)
                .iter()
                .map(|&v| projector.camera_space(apply(&m, v)))
                .collect::<Option<Vec<V3>>>()
            else {
                continue;
            };
            let corners: [V3; 8] = corners.try_into().unwrap();
            let Some(screen) = corners
                .iter()
                .map(|&c| projector.screen(c))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let center = corners
                .iter()
                .fold([0.0; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]])
                .map(|x| x / 8.0);
            let home_face =
                Face::from_vector(std::array::from_fn(|i| if i == axis { home[i] } else { 0 }))
                    .unwrap();
            let base = color(StickerId {
                piece,
                home: home_face,
            });
            let mut planes = [([0.0; 3], [0.0; 3]); 6];
            let mut quads = Vec::new();
            for (plane, face) in planes.iter_mut().zip(FACES) {
                let v = face.map(|i| corners[i]);
                let mut n = cross(sub(v[2], v[0]), sub(v[3], v[1]));
                if dot(n, sub(v[0], center)) < 0.0 {
                    n = n.map(|x| -x);
                }
                *plane = (n, v[0]);
                let fc = v
                    .iter()
                    .fold([0.0; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]])
                    .map(|x| x / 4.0);
                if dot(n, sub(eye, fc)) <= 0.0 {
                    continue; // faces away
                }
                let mut points = face.map(|i| screen[i]);
                let area = signed_area(&points);
                // Edge-on faces would be slivers, which anti-aliasing turns into spikes.
                if area.abs() < 1.0 {
                    continue;
                }
                if area < 0.0 {
                    points.reverse();
                }
                let lit = dot(normalize(n), light).max(0.0);
                let shade = style.ambient + (1.0 - style.ambient) * lit;
                quads.push((points, shaded(base, shade), (n, v[0])));
            }
            if quads.is_empty() {
                continue;
            }
            let (min, max) = screen.iter().fold(
                (pos2(f32::MAX, f32::MAX), pos2(f32::MIN, f32::MIN)),
                |(lo, hi), p| (lo.min(*p), hi.max(*p)),
            );
            solids.push(Solid {
                id: StickerId {
                    piece,
                    home: home_face,
                },
                corners,
                center,
                planes,
                quads,
                min,
                max,
            });
        }
    }

    // Paint order: a topological sort of "is hidden by" over stickers that overlap
    // on screen, farthest first among those free to go; a cycle (rare) is broken at
    // its farthest sticker.
    let n = solids.len();
    let mut behind: Vec<Vec<usize>> = vec![Vec::new(); n]; // behind[a]: drawn after a
    let mut blockers = vec![0usize; n];
    for a in 0..n {
        for b in a + 1..n {
            if solids[a].overlaps(&solids[b]) {
                let (back, front) = if solids[a].in_front_of(&solids[b], eye) {
                    (b, a)
                } else {
                    (a, b)
                };
                behind[back].push(front);
                blockers[front] += 1;
            }
        }
    }
    let distance = |i: usize| {
        let c = solids[i].center;
        dot(sub(c, eye), sub(c, eye))
    };
    let mut done = vec![false; n];
    let mut order = Vec::with_capacity(n);
    for _ in 0..n {
        let next = (0..n)
            .filter(|&i| !done[i])
            .max_by(|&a, &b| {
                (blockers[a] == 0)
                    .cmp(&(blockers[b] == 0))
                    .then(distance(a).total_cmp(&distance(b)))
            })
            .unwrap();
        #[cfg(test)]
        CYCLES.with(|c| c.set(c.get() + usize::from(blockers[next] > 0)));
        done[next] = true;
        order.push(next);
        for &f in &behind[next] {
            blockers[f] = blockers[f].saturating_sub(1);
        }
    }

    let mut out = Vec::with_capacity(6 * n);
    for i in order {
        let s = &solids[i];
        for &(points, fill, plane) in &s.quads {
            out.push(Quad {
                points,
                fill,
                plane,
                sticker: s.id,
            });
        }
    }
    out
}

/// The sticker drawn at screen point `p`, if any (the last painted face holding it).
pub fn pick(quads: &[Quad], p: Pos2) -> Option<StickerId> {
    quads
        .iter()
        .rev()
        .find(|q| {
            (0..4).all(|i| {
                let (a, b) = (q.points[i], q.points[(i + 1) % 4]);
                (b - a).x * (p - a).y - (b - a).y * (p - a).x >= 0.0
            })
        })
        .map(|q| q.sticker)
}

/// The cell sticker `id` of `oracle` is on now.
pub fn sticker_cell(oracle: &Oracle, id: StickerId) -> Face {
    let g = oracle.pieces[id.piece as usize];
    Face::from_vector(g.apply(id.home.vector())).unwrap()
}

fn shaded(c: Color32, k: f32) -> Color32 {
    let f = |x: u8| (f32::from(x) * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// The cell each visible sticker of `oracle` is on now, with its home cell.
#[cfg(test)]
pub fn sticker_cells(oracle: &Oracle) -> Vec<(u8, Face, Face)> {
    let mut out = Vec::new();
    for piece in 0..N_POSITIONS as u8 {
        let g = oracle.pieces[piece as usize];
        let home = position_vector(piece);
        for axis in 0..4 {
            let mut n = [0; 4];
            n[axis] = home[axis];
            let now = Face::from_vector(g.apply(n)).unwrap();
            out.push((
                oracle.position_of(piece),
                now,
                Face::from_vector(n).unwrap(),
            ));
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use hypersolve_core::twist::cell_twists;

    fn close(a: &M4, b: &M4) -> bool {
        (0..4).all(|r| (0..4).all(|c| (a[r][c] - b[r][c]).abs() < 1e-4))
    }

    #[test]
    fn partial_rotations_end_at_the_twist() {
        for f in Face::ALL {
            for &(rot, _) in cell_twists(f) {
                let a = f.axis().index();
                assert!(close(&partial_rotation(rot, a, 0.0), &IDENTITY));
                assert!(
                    close(&partial_rotation(rot, a, 1.0), &matrix(rot)),
                    "{f:?} {rot:?}"
                );
                // Halfway twice is the whole way.
                let h = partial_rotation(rot, a, 0.5);
                assert!(close(&mul(&h, &h), &matrix(rot)));
            }
        }
    }

    #[test]
    fn solved_has_one_color_per_cell() {
        for (_, now, home) in sticker_cells(&Oracle::SOLVED) {
            assert_eq!(now, home);
        }
        let rect = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(400.0, 400.0));
        let quads = project(
            &Oracle::SOLVED,
            None,
            &Camera::default(),
            &Projection::default(),
            &Style::default(),
            rect,
            None,
        );
        // 56 stickers are shown (O's 8 hidden), each with 1 to 3 faces towards us.
        let stickers: std::collections::HashSet<_> = quads.iter().map(|q| q.sticker).collect();
        assert!(
            stickers.len() > 40 && stickers.len() <= 56,
            "{}",
            stickers.len()
        );
        assert!(stickers.iter().all(|s| s.home != Face::O));
        assert!(
            quads
                .iter()
                .all(|q| q.points.iter().all(|p| rect.contains(*p)))
        );
    }

    #[test]
    fn twists_move_stickers_as_the_oracle_does() {
        // A twist of R moves exactly the stickers on R's eight pieces, and turns
        // them as its rotation does.
        let rot = cell_twists(Face::R)[0].0;
        let t = Twist::new(Face::R, rot, Layer::This).unwrap();
        let mut o = Oracle::SOLVED;
        o.twist(t);
        for ((p0, c0, h0), (p1, c1, h1)) in sticker_cells(&Oracle::SOLVED)
            .into_iter()
            .zip(sticker_cells(&o))
        {
            assert_eq!(h0, h1);
            if t.affects(p0) {
                let n = rot.apply(c0.vector());
                assert_eq!(c1.vector(), n);
                assert_eq!(
                    p1,
                    hypersolve_core::geometry::position_index(rot.apply(position_vector(p0)))
                );
            } else {
                assert_eq!((p0, c0), (p1, c1));
            }
        }
    }

    #[test]
    fn projection_of_solved_is_symmetric() {
        // Looking straight on, the view is mirror symmetric left to right.
        let camera = camera(0.0, 0.0);
        let rect = Rect::from_center_size(Pos2::ZERO, eframe::egui::vec2(400.0, 400.0));
        let quads = project(
            &Oracle::SOLVED,
            None,
            &camera,
            &Projection::default(),
            &Style::default(),
            rect,
            None,
        );
        let key = |p: Pos2| ((p.x * 10.0).round() as i32, (p.y * 10.0).round() as i32);
        let mut a: Vec<_> = quads.iter().flat_map(|q| q.points.map(key)).collect();
        let mut b: Vec<_> = a.iter().map(|&(x, y)| (-x, y)).collect();
        a.sort();
        b.sort();
        a.dedup();
        b.dedup();
        assert_eq!(a, b);
    }

    const X: V3 = [1.0, 0.0, 0.0];
    const Y: V3 = [0.0, 1.0, 0.0];

    /// The camera turned about the vertical axis, then the horizontal one.
    fn camera(yaw: f32, pitch: f32) -> Camera {
        Camera {
            orbit: Quat::turn(X, pitch).after(Quat::turn(Y, yaw)),
            zoom: 1.0,
        }
    }

    #[test]
    fn dragging_turns_the_puzzle_with_the_pointer_from_any_angle() {
        let close = |a: V3, b: V3| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4);
        for start in [
            camera(0.0, 0.0),
            Camera::default(),
            // Straight from above and below, and past them.
            camera(0.7, std::f32::consts::FRAC_PI_2),
            camera(0.7, -std::f32::consts::FRAC_PI_2),
            camera(-2.0, 2.5),
        ] {
            for delta in [[30.0, 0.0], [0.0, 30.0], [-20.0, 50.0]] {
                let mut c = start;
                c.drag(delta.into(), 0.01);
                // What was nearest the camera went the way the pointer did.
                let moved = c.orbit.after(start.orbit.inverse()).columns()[2];
                let [x, y] = delta;
                let n = f32::hypot(x, y);
                let (s, cos) = (n * 0.01).sin_cos();
                assert!(close(moved, [s * x / n, -s * y / n, cos]), "{moved:?}");
                // Dragging back returns.
                c.drag(-Vec2::from(delta), 0.01);
                assert!((0..3).all(|i| close(c.orbit.columns()[i], start.orbit.columns()[i])));
            }
        }
        // Rounding doesn't add up.
        let mut c = Camera::default();
        for i in 0..100_000 {
            c.drag([(i % 7) as f32 - 3.0, (i % 5) as f32 - 2.0].into(), 0.01);
        }
        let [a, b, d] = c.orbit.columns();
        assert!(close(cross(a, b), d) && (dot(a, a) - 1.0).abs() < 1e-4);
    }

    /// Views to check: camera angles (including edge-on ones) and twists under way.
    pub fn views() -> Vec<(Oracle, Option<Motion>, Camera, Projection)> {
        let mut scrambled = Oracle::SOLVED;
        for (i, f) in Face::ALL.into_iter().enumerate() {
            scrambled.twist(Twist::new(f, cell_twists(f)[i * 5 % 23].0, Layer::This).unwrap());
        }
        let twist = Twist::new(Face::U, cell_twists(Face::U)[13].0, Layer::This).unwrap();
        let mut v = Vec::new();
        for yaw in [0.0, 0.3, -0.6, std::f32::consts::FRAC_PI_4, 2.0] {
            for pitch in [0.0, 0.5, -1.2, std::f32::consts::FRAC_PI_2 - 0.01] {
                for (o, progress) in [(Oracle::SOLVED, None), (scrambled, Some(0.37))] {
                    for proj in [
                        Projection::default(),
                        Projection {
                            fov_4d: 160.0,
                            fov_3d: 100.0,
                            ..Projection::default()
                        },
                        Projection {
                            fov_4d: 5.0,
                            fov_3d: 1.0,
                            cell_scale: 1.0,
                            sticker_scale: 1.0,
                        },
                    ] {
                        let motion = progress.map(|progress| Motion::of_twist(twist, progress));
                        v.push((o, motion, camera(yaw, pitch), proj));
                    }
                }
            }
        }
        v
    }

    #[test]
    fn faces_are_convex_with_area_and_on_screen() {
        let rect = Rect::from_center_size(Pos2::ZERO, eframe::egui::vec2(500.0, 500.0));
        for (o, m, camera, proj) in views() {
            for q in project(&o, m, &camera, &proj, &Style::default(), rect, None) {
                let p = q.points;
                assert!(signed_area(&p) >= 1.0, "{camera:?} {proj:?}");
                for i in 0..4 {
                    let (a, b, c) = (p[i], p[(i + 1) % 4], p[(i + 2) % 4]);
                    let turn = (b - a).x * (c - b).y - (b - a).y * (c - b).x;
                    assert!(turn >= -1e-2, "not convex: {p:?}");
                }
                assert!(p.iter().all(|p| p.x.abs() < 1e4 && p.y.abs() < 1e4));
            }
        }
    }

    /// The paint order agrees with a depth buffer: at each sampled pixel, the face
    /// painted last is the nearest one along the ray through it.
    #[test]
    fn paint_order_matches_a_depth_buffer() {
        let size = 300.0;
        let rect = Rect::from_center_size(Pos2::ZERO, eframe::egui::vec2(size, size));
        let inside = |p: &[Pos2; 4], x: Pos2| {
            (0..4).all(|i| {
                let (a, b) = (p[i], p[(i + 1) % 4]);
                (b - a).x * (x - a).y - (b - a).y * (x - a).x >= 0.0
            })
        };
        let (mut wrong, mut covered) = (0, 0);
        // At a tiny 4D field of view with full-size stickers, the side cells flatten
        // onto I and stickers intersect: no paint order is right, so skip it.
        for (o, m, camera, proj) in views().into_iter().filter(|v| v.3.fov_4d > 10.0) {
            let (w0, c0) = (wrong, covered);
            let quads = project(&o, m, &camera, &proj, &Style::default(), rect, None);
            let (eye, _) = Projector::new(&camera, &proj, rect).ray(Pos2::ZERO);
            let ray = |p| Projector::new(&camera, &proj, rect).ray(p).1;
            for i in 0..60 {
                for j in 0..60 {
                    let px = pos2(
                        -size / 2.0 + (i as f32 + 0.5) * size / 60.0,
                        -size / 2.0 + (j as f32 + 0.5) * size / 60.0,
                    );
                    let dir = ray(px);
                    let hits: Vec<(usize, f32)> = quads
                        .iter()
                        .enumerate()
                        .filter(|(_, q)| inside(&q.points, px))
                        .map(|(k, q)| {
                            let (n, c) = q.plane;
                            (k, dot(n, sub(c, eye)) / dot(n, dir))
                        })
                        .collect();
                    let Some(&(top, _)) = hits.last() else {
                        continue;
                    };
                    covered += 1;
                    let nearest = hits.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                    // Faces of one sticker never overlap, so compare stickers.
                    if quads[nearest.0].sticker != quads[top].sticker {
                        wrong += 1;
                    }
                }
            }
            if wrong - w0 > 0 {
                eprintln!(
                    "{:5} / {:5} {:?} motion {} fov4 {} fov3 {}",
                    wrong - w0,
                    covered - c0,
                    camera.orbit,
                    m.is_some(),
                    proj.fov_4d,
                    proj.fov_3d
                );
            }
        }
        assert_eq!(CYCLES.with(|c| c.get()), 0, "ordering cycles");
        // A few samples land exactly on an edge two stickers share.
        assert!(
            wrong * 10_000 <= covered,
            "{wrong} of {covered} pixels show a hidden sticker"
        );
    }
}
