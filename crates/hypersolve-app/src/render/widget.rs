//! The puzzle view as an egui widget.
//!
//! - Hover a sticker to show the twist gizmo in its cell ([`super::gizmo`]): click a
//!   face, edge or corner of it to twist the cell about it (left and right turn
//!   opposite ways; middle-click a face for a half turn; with Shift, turn the whole
//!   puzzle instead).
//! - The camera: drag to orbit, Ctrl-click a cell to turn the 4D view so that cell
//!   is in the middle, scroll to zoom, double-click empty space to reset.
//! - Twists from anywhere (the gizmo, buttons, typed sequences, undo) animate in
//!   turn.
//!
//! **Camera turns are recorded as whole-puzzle rotations**, in an end's
//! view. Once the camera has turned nearer to another of the 192 orientations than
//! the one recorded (counting from the default camera), that rotation is recorded
//! at the caret and the camera is turned back by it, so nothing on screen jumps.
//! Until the next twist, further turns amend that one rotation, and turning back
//! removes it. So turning it halfway about its own U-D axis and twisting the cell now on
//! the right records `xz2 RU`: the twists say what was turned as the user saw it. Ctrl-click
//! turns the camera too, so it is recorded at once.
//!
//! The camera's 4D part is [`PuzzleView`]'s `base`, one of the 192 rotations; its 3D
//! part is the shared [`Camera`]'s orbit. The view draws the puzzle turned by
//! `base`, and works in those drawn coordinates; twists are turned back into
//! physical ones as they are recorded.

use std::collections::VecDeque;

use eframe::egui::{self, Color32, CursorIcon, PointerButton, Pos2, Sense, Shape, Stroke};
use hypersolve_core::geometry::Vec4;
use hypersolve_core::moves::rotation_twists;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::{Face, Layer, SignedPerm, Twist};
use serde::{Deserialize, Serialize};

use super::geometry::{
    Camera, Look, Motion, Projection, Projector, Quad, Style, pick, project, sticker_cell,
};
use super::gizmo::{self, Element};
use crate::state::Session;

/// How the view moves and is controlled (the View tab's settings).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    /// Seconds for one twist when nothing else is queued.
    pub twist_seconds: f32,
    /// Extra speed per queued twist, so long sequences catch up.
    pub catch_up: f32,
    /// Ease twists in and out rather than turning at a constant speed.
    pub smooth: bool,
    /// Whether a left click twists clockwise (as written in notation) rather than
    /// anticlockwise.
    pub left_click_clockwise: bool,
    /// Gizmo size, as a fraction of the cell.
    pub gizmo_size: f32,
    /// Gizmo opacity (0..1); the face under the pointer is drawn stronger.
    pub gizmo_opacity: f32,
    /// Camera turn per point dragged, degrees.
    pub orbit_speed: f32,
    /// Zoom per point scrolled, as a fraction.
    pub zoom_speed: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Controls {
            twist_seconds: 0.2,
            catch_up: 0.5,
            smooth: true,
            left_click_clockwise: true,
            gizmo_size: 0.85,
            gizmo_opacity: 0.25,
            orbit_speed: 0.45,
            zoom_speed: 0.002,
        }
    }
}

/// Something the view animates.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// A physical twist from the session; `held` when it is a rotation recorded
    /// from the camera, which the camera undoes, so it is not animated.
    Twist { twist: Twist, held: bool },
    /// A turn of the camera's 4D part, as a whole-puzzle rotation of what is drawn.
    View(Twist),
}

/// A rotation recorded from the camera, at the caret.
#[derive(Debug)]
struct Live {
    /// How many twists spell it (before the caret).
    n: usize,
    rotation: SignedPerm,
    /// The session's timeline and caret just after, to tell whether anything has
    /// happened since.
    timeline: Vec<Twist>,
    cursor: usize,
}

#[derive(Debug)]
pub struct PuzzleView {
    /// The state drawn (physical), before any queued steps.
    shown: Oracle,
    /// The camera's 4D part: the puzzle is drawn turned by this. `base` is after
    /// the queued steps, `shown_base` before them.
    base: SignedPerm,
    shown_base: SignedPerm,
    queue: VecDeque<Step>,
    /// The rotation last recorded from the camera, while it can still change.
    live: Option<Live>,
    /// How far through `queue[0]` (0..1).
    progress: f32,
    /// The cell under the pointer, whose gizmo is shown.
    cell: Option<Face>,
    /// Last frame's faces and gizmo, for finding what is under the pointer.
    quads: Vec<Quad>,
    gizmo: Vec<Element>,
}

impl Default for PuzzleView {
    fn default() -> Self {
        PuzzleView {
            shown: Oracle::SOLVED,
            base: SignedPerm::IDENTITY,
            shown_base: SignedPerm::IDENTITY,
            queue: VecDeque::new(),
            live: None,
            progress: 0.0,
            cell: None,
            quads: Vec::new(),
            gizmo: Vec::new(),
        }
    }
}

/// The view's settings, borrowed together.
pub struct ViewSettings<'a> {
    pub camera: &'a mut Camera,
    pub projection: &'a Projection,
    pub style: &'a Style,
    pub controls: &'a Controls,
    /// Whether clicks twist the puzzle; otherwise it is only shown, with no gizmo.
    pub editable: bool,
    /// The colors to start from in place of a solved puzzle's.
    pub look: Option<&'a Look>,
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    /// A face of the gizmo of a cell.
    Gizmo(Face, Vec4),
    /// A sticker on a cell (its gizmo isn't under the pointer).
    Cell(Face),
}

impl PuzzleView {
    /// Takes new twists from the session; if the session changed some other way
    /// (a new session, a scramble), jumps straight to it.
    fn sync(&mut self, session: &mut Session) {
        self.take(session, 0);
        let mut end = self.shown;
        for step in &self.queue {
            if let Step::Twist { twist, .. } = *step {
                end.twist(twist);
            }
        }
        if end != *session.oracle() {
            self.shown = *session.oracle();
            self.shown_base = self.base;
            self.queue.clear();
            self.progress = 0.0;
        }
    }

    /// Queues the session's new twists, the first `held` of them held rotations.
    fn take(&mut self, session: &mut Session, held: usize) {
        let new = session.take_animation();
        self.queue
            .extend(new.into_iter().enumerate().map(|(i, twist)| Step::Twist {
                twist,
                held: i < held,
            }));
    }

    /// Finishes `step`'s change to what is drawn.
    fn finish(&mut self, step: Step) {
        match step {
            Step::Twist { twist, held } => {
                self.shown.twist(twist);
                if held {
                    self.shown_base = self.shown_base.compose(twist.rotation().inverse());
                }
            }
            Step::View(t) => self.shown_base = t.rotation().compose(self.shown_base),
        }
    }

    /// Finishes the held rotations at the front of the queue, which don't animate.
    fn skip_held(&mut self) {
        while let Some(&step @ Step::Twist { held: true, .. }) = self.queue.front() {
            self.queue.pop_front();
            self.finish(step);
        }
    }

    /// Finishes every queued step at once.
    fn finish_all(&mut self) {
        while let Some(step) = self.queue.pop_front() {
            self.finish(step);
        }
        self.progress = 0.0;
    }

    /// The state as drawn: `shown` turned by the camera's 4D part.
    fn drawn(&self) -> Oracle {
        let mut o = self.shown;
        for t in rotation_twists(self.shown_base) {
            o.twist(t);
        }
        o
    }

    /// Records the camera's turn, if it has passed a whole-puzzle rotation: at the
    /// caret, merged into the rotation recorded there last time if nothing has
    /// happened since (so turning back removes it). The camera is turned back by
    /// the same amount, so nothing on screen moves.
    fn follow_camera(&mut self, session: &mut Session, camera: &Camera) {
        self.sync(session);
        let turn = nearest_rotation(camera, self.base);
        if turn == SignedPerm::IDENTITY {
            return;
        }
        let live = self
            .live
            .take()
            .filter(|l| session.cursor() == l.cursor && session.timeline() == l.timeline);
        let rotation = match &live {
            Some(l) => turn.compose(l.rotation),
            None => turn,
        };
        let twists = rotation_twists(rotation);
        match live {
            Some(l) => session.amend_before_caret(l.n, &twists),
            None => session.push_all(twists.iter().copied()),
        }
        self.base = self.base.compose(turn.inverse());
        self.take(session, usize::MAX);
        // Turned back, there is nothing left to amend.
        self.live = (!twists.is_empty()).then(|| Live {
            n: twists.len(),
            rotation,
            timeline: session.timeline().to_vec(),
            cursor: session.cursor(),
        });
    }

    /// Records the twist `drawn` (in drawn coordinates), after the camera's turn.
    fn record(&mut self, session: &mut Session, drawn: Twist, camera: &Camera) {
        self.follow_camera(session, camera);
        session.push(drawn.conjugated(self.base.inverse()));
        self.take(session, 0);
        self.live = None;
    }

    /// Whether no twist is animating.
    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
    }

    fn advance(&mut self, dt: f32, controls: &Controls) {
        self.skip_held();
        if self.queue.is_empty() {
            return;
        }
        let speed = 1.0 + self.queue.len() as f32 * controls.catch_up;
        self.progress += dt * speed / controls.twist_seconds.max(0.01);
        while self.progress >= 1.0 {
            let Some(step) = self.queue.pop_front() else {
                break;
            };
            self.finish(step);
            self.skip_held();
            self.progress -= 1.0;
        }
        if self.queue.is_empty() {
            self.progress = 0.0;
        }
    }

    /// Forgets the camera's turn so far, so that it isn't recorded in what is shown
    /// next: the puzzle is shown the way up that suits the camera best.
    pub fn settle(&mut self, camera: &Camera) {
        self.finish_all();
        self.live = None;
        self.base = nearest_rotation(camera, SignedPerm::IDENTITY).inverse();
        self.shown_base = self.base;
    }

    /// What is under `p`: the shown gizmo first, then the stickers.
    fn target(&self, p: Pos2) -> Option<Target> {
        if let Some(cell) = self.cell
            && let Some(dir) = gizmo::pick(&self.gizmo, p)
        {
            return Some(Target::Gizmo(cell, dir));
        }
        pick(&self.quads, p).map(|id| Target::Cell(sticker_cell(&self.drawn(), id)))
    }

    /// What clicking `target` does: a twist or a camera turn, in drawn coordinates.
    fn click(
        &self,
        target: Target,
        button: PointerButton,
        mods: egui::Modifiers,
        controls: &Controls,
    ) -> Option<Click> {
        let cell = match target {
            Target::Gizmo(cell, _) | Target::Cell(cell) => cell,
        };
        if mods.command && button == PointerButton::Primary {
            return gizmo::recenter(cell).map(Click::View);
        }
        let Target::Gizmo(cell, dir) = target else {
            return None;
        };
        let layer = if mods.shift { Layer::Both } else { Layer::This };
        let (inverse, double) = match button {
            PointerButton::Primary => (!controls.left_click_clockwise, false),
            PointerButton::Secondary => (controls.left_click_clockwise, false),
            PointerButton::Middle => (false, true),
            _ => return None,
        };
        gizmo::twist(cell, dir, layer, inverse, double).map(Click::Twist)
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, session: &mut Session, view: ViewSettings<'_>) {
        let ViewSettings {
            camera,
            projection,
            style,
            controls,
            editable,
            look,
        } = view;
        self.sync(session);
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());

        steer(camera, ui, &response, controls);

        let target = response
            .hover_pos()
            .filter(|_| editable && !response.dragged())
            .and_then(|p| self.target(p));
        for button in [
            PointerButton::Primary,
            PointerButton::Secondary,
            PointerButton::Middle,
        ] {
            if response.clicked_by(button) {
                let mods = ui.input(|i| i.modifiers);
                match target.and_then(|t| self.click(t, button, mods, controls)) {
                    Some(Click::Twist(t)) => self.record(session, t, camera),
                    Some(Click::View(r)) => {
                        // Turn the camera (animated), then record it at once.
                        self.base = r.rotation().compose(self.base);
                        self.queue.push_back(Step::View(r));
                        self.follow_camera(session, camera);
                    }
                    None => {}
                }
            }
        }
        if response.double_clicked() && target.is_none() {
            // Back to the default view of the puzzle as it is (its rotations stay).
            *camera = Camera::default();
            self.finish_all();
            self.live = None;
            self.base = SignedPerm::IDENTITY;
            self.shown_base = SignedPerm::IDENTITY;
        }
        if editable {
            self.follow_camera(session, camera);
        }
        // The gizmo follows the cell under the pointer, and stays while the pointer
        // is on it (even over another cell's stickers).
        self.cell = match target {
            Some(Target::Gizmo(cell, _)) | Some(Target::Cell(cell)) => Some(cell),
            None => None,
        };
        let hovered_dir = match target {
            Some(Target::Gizmo(_, dir)) => Some(dir),
            _ => None,
        };
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
        } else if hovered_dir.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        self.advance(ui.input(|i| i.stable_dt).min(0.1), controls);
        let ease = |t: f32| {
            if controls.smooth {
                t * t * (3.0 - 2.0 * t)
            } else {
                t
            }
        };
        let motion = self.queue.front().map(|&step| {
            let t = match step {
                Step::Twist { twist, .. } => twist.conjugated(self.shown_base),
                Step::View(t) => t,
            };
            Motion::of_twist(t, ease(self.progress))
        });
        let drawn = self.drawn();
        if motion.is_some() {
            ui.ctx().request_repaint();
        }
        self.quads = project(&drawn, motion, camera, projection, style, rect, look);
        let painter = ui.painter_at(rect);
        painter.extend(shapes(&self.quads, style));

        let projector = Projector::new(camera, projection, rect);
        self.gizmo = match self.cell {
            Some(cell) if cell != Face::O => {
                gizmo::elements(cell, &projector, projection.cell_scale, controls.gizmo_size)
            }
            _ => Vec::new(),
        };
        painter.extend(gizmo_shapes(&self.gizmo, hovered_dir, controls));
    }
}

/// Turns the camera when dragged, and zooms when scrolled or pinched.
pub fn steer(camera: &mut Camera, ui: &egui::Ui, response: &egui::Response, controls: &Controls) {
    if response.dragged() {
        camera.drag(response.drag_delta(), controls.orbit_speed.to_radians());
    }
    if response.hovered() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let zoom = pinch * (scroll * controls.zoom_speed).exp();
        camera.zoom = (camera.zoom * zoom).clamp(0.3, 4.0);
    }
}

/// A click's effect, in drawn coordinates.
#[derive(Clone, Copy, Debug)]
enum Click {
    Twist(Twist),
    /// Turn the camera's 4D part by this whole-puzzle rotation.
    View(Twist),
}

/// The whole-puzzle rotation nearest to how the camera has turned from its default:
/// its 3D orbit after its 4D part `base`, relative to the default orbit. None until it is
/// clearly nearer than no rotation.
fn nearest_rotation(camera: &Camera, base: SignedPerm) -> SignedPerm {
    let home = Camera::default().orbit;
    // Where the camera, relative to its default, takes the first three axes.
    let columns = home.inverse().after(camera.orbit).columns();
    // Where it takes each axis after `base`.
    let turned: [[f32; 4]; 4] = std::array::from_fn(|i| {
        let mut e = [0; 4];
        e[i] = 1;
        let [x, y, z, w] = base.apply(e).map(f32::from);
        let [a, b, c] = columns;
        let v = |i: usize| x * a[i] + y * b[i] + z * c[i];
        [v(0), v(1), v(2), w]
    });
    let score = |r: SignedPerm| -> f32 {
        (0..4)
            .map(|i| {
                let (axis, sign) = r.image(i);
                f32::from(sign) * turned[i][axis]
            })
            .sum()
    };
    let nearest = *SignedPerm::rotations()
        .iter()
        .max_by(|a, b| score(**a).total_cmp(&score(**b)))
        .expect("there are rotations");
    // It has to be nearer by a few degrees, or halfway between two the camera would be
    // turned back and forth.
    if score(nearest) > score(SignedPerm::IDENTITY) + 0.15 {
        nearest
    } else {
        SignedPerm::IDENTITY
    }
}

/// The gizmo's faces, translucent, with the one under the pointer stronger.
fn gizmo_shapes(elements: &[Element], hovered: Option<Vec4>, controls: &Controls) -> Vec<Shape> {
    let base = controls.gizmo_opacity.clamp(0.0, 1.0);
    let mut out = Vec::new();
    for e in elements {
        let strength = if Some(e.dir) == hovered {
            (base * 2.5).min(0.9)
        } else {
            base
        };
        let alpha = (strength * 255.0).round() as u8;
        let mut mesh = egui::Mesh::default();
        for &p in &e.points {
            mesh.colored_vertex(p, Color32::from_white_alpha(alpha));
        }
        for i in 1..e.points.len() as u32 - 1 {
            mesh.add_triangle(0, i, i + 1);
        }
        out.push(Shape::mesh(mesh));
        let edge = Stroke::new(1.0, Color32::from_white_alpha(alpha.saturating_add(40)));
        for i in 0..e.points.len() {
            out.push(Shape::line_segment(
                [e.points[i], e.points[(i + 1) % e.points.len()]],
                edge,
            ));
        }
    }
    out
}

/// The shapes to paint `quads`, in order.
///
/// egui's polygon outlines and anti-aliased fills join edges with unlimited miters,
/// so a face seen nearly edge-on (a sliver with corners of a fraction of a degree)
/// throws spikes hundreds of pixels long. So each face is filled as a plain
/// two-triangle mesh, and outlined with separate line segments, which have no joins.
pub fn shapes(quads: &[Quad], style: &Style) -> Vec<Shape> {
    let alpha = (style.outline_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let outline = Stroke::new(style.outline_width, egui::Color32::from_black_alpha(alpha));
    let outlined = style.outline_width > 0.0 && alpha > 0;
    let mut out = Vec::with_capacity(quads.len() * 5);
    for q in quads {
        let mut mesh = egui::Mesh::default();
        for &p in &q.points {
            mesh.colored_vertex(p, q.fill);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        out.push(Shape::mesh(mesh));
        if outlined {
            for i in 0..4 {
                out.push(Shape::line_segment(
                    [q.points[i], q.points[(i + 1) % 4]],
                    outline,
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::geometry::Quat;
    use crate::render::geometry::tests::views;
    use egui::epaint::{TessellationOptions, Tessellator};
    use egui::{Pos2, Rect, vec2};

    use crate::state::format_twists;
    use hypersolve_core::notation::parse_sequence;

    /// Turns the camera about the puzzle's vertical axis.
    fn spin(camera: &mut Camera, angle: f32) {
        camera.orbit = camera.orbit.after(Quat::turn([0.0, 1.0, 0.0], angle));
    }

    fn tw(s: &str) -> Twist {
        parse_sequence(s).unwrap()[0]
    }

    /// Records `drawn` in `view` and checks that what is drawn changes by exactly
    /// that twist: the recorded rotation doesn't move anything on screen.
    fn record_checked(view: &mut PuzzleView, session: &mut Session, drawn: Twist, camera: &Camera) {
        view.finish_all();
        let mut expected = view.drawn();
        expected.twist(drawn);
        view.record(session, drawn, camera);
        view.finish_all();
        assert_eq!(view.drawn(), expected);
        assert_eq!(*session.oracle(), view.shown);
    }

    #[test]
    fn twists_with_the_default_camera_record_no_rotation() {
        let (mut view, mut session, camera) =
            (PuzzleView::default(), Session::default(), Camera::default());
        record_checked(&mut view, &mut session, tw("RU"), &camera);
        record_checked(&mut view, &mut session, tw("{1-2}UF"), &camera);
        assert_eq!(format_twists(session.timeline()), "RU wx");
    }

    /// Turning halfway about U-D and twisting the cell now on the right (drawn as L)
    /// records the half turn, then RU.
    #[test]
    fn an_orbit_is_recorded_with_the_next_twist() {
        let (mut view, mut session) = (PuzzleView::default(), Session::default());
        let mut camera = Camera::default();
        spin(&mut camera, std::f32::consts::PI);
        record_checked(&mut view, &mut session, tw("LU"), &camera);
        assert_eq!(format_twists(session.timeline()), "xz2 RU");
        // Nothing more to record until the camera turns again.
        record_checked(&mut view, &mut session, tw("UF"), &camera);
        assert_eq!(session.timeline().len(), 3);
        // A small orbit rounds to no rotation.
        spin(&mut camera, 0.3);
        record_checked(&mut view, &mut session, tw("UF"), &camera);
        assert_eq!(session.timeline().len(), 4);
        // The rotation and the twist are separate edits.
        let mut fresh = (PuzzleView::default(), Session::default());
        let mut turned = Camera::default();
        spin(&mut turned, std::f32::consts::FRAC_PI_2);
        record_checked(&mut fresh.0, &mut fresh.1, tw("RU"), &turned);
        assert_eq!(fresh.1.timeline().len(), 2);
        fresh.1.undo();
        assert_eq!(fresh.1.timeline().len(), 1);
        fresh.1.undo();
        assert!(fresh.1.timeline().is_empty());
    }

    /// Turning the camera records a rotation as soon as it passes one, without
    /// moving anything on screen; turning on amends it, and turning back removes it.
    #[test]
    fn camera_turns_are_recorded_live() {
        let (mut view, mut session) = (PuzzleView::default(), Session::default());
        let mut camera = Camera::default();
        let follow = |view: &mut PuzzleView, session: &mut Session, camera: &Camera| {
            view.finish_all();
            let before = view.drawn();
            view.follow_camera(session, camera);
            view.finish_all();
            assert_eq!(view.drawn(), before);
            assert_eq!(*session.oracle(), view.shown);
        };
        follow(&mut view, &mut session, &camera);
        assert!(session.timeline().is_empty());
        spin(&mut camera, std::f32::consts::FRAC_PI_2);
        follow(&mut view, &mut session, &camera);
        assert_eq!(session.timeline().len(), 1);
        spin(&mut camera, std::f32::consts::FRAC_PI_2);
        follow(&mut view, &mut session, &camera);
        assert_eq!(format_twists(session.timeline()), "xz2");
        spin(&mut camera, -std::f32::consts::PI);
        follow(&mut view, &mut session, &camera);
        assert!(session.timeline().is_empty() && !session.can_undo());
        // Turning again is a new edit.
        spin(&mut camera, std::f32::consts::PI);
        follow(&mut view, &mut session, &camera);
        assert!(session.can_undo());
        spin(&mut camera, -std::f32::consts::PI);
        follow(&mut view, &mut session, &camera);
        // After a twist, the next turn is a new rotation.
        record_checked(&mut view, &mut session, tw("RU"), &camera);
        spin(&mut camera, std::f32::consts::PI);
        follow(&mut view, &mut session, &camera);
        assert_eq!(format_twists(session.timeline()), "RU xz2");
        // One undo takes back the whole rotation, however it was built.
        session.undo();
        assert_eq!(format_twists(session.timeline()), "RU");
    }

    /// However the camera is dragged, what is recorded settles at once, and what is drawn
    /// stays put.
    #[test]
    fn a_recorded_rotation_does_not_flicker() {
        let (mut view, mut session) = (PuzzleView::default(), Session::default());
        let mut camera = Camera::default();
        let mut recorded = 0;
        for i in 0..400 {
            if i < 200 {
                // Past each eighth of a turn exactly.
                spin(&mut camera, std::f32::consts::FRAC_PI_8 / 2.0);
            } else {
                camera.drag(vec2(30.0, (i % 7) as f32 * 8.0 - 20.0), 0.005);
            }
            let before = session.timeline().to_vec();
            view.follow_camera(&mut session, &camera);
            view.finish_all();
            recorded += usize::from(before != session.timeline());
            let settled = session.timeline().to_vec();
            for _ in 0..2 {
                view.follow_camera(&mut session, &camera);
                assert_eq!(session.timeline(), settled);
            }
        }
        assert!(recorded > 50);
    }

    /// Ctrl-click turns the 4D camera and is recorded at once.
    #[test]
    fn a_recentering_is_recorded_at_once() {
        let (mut view, mut session, camera) =
            (PuzzleView::default(), Session::default(), Camera::default());
        let r = gizmo::recenter(Face::R).unwrap();
        let mut expected = view.drawn();
        expected.twist(r);
        view.base = r.rotation().compose(view.base);
        view.queue.push_back(Step::View(r));
        view.follow_camera(&mut session, &camera);
        assert_eq!(session.timeline(), &[r]);
        assert_eq!(view.base, SignedPerm::IDENTITY);
        view.finish_all();
        assert_eq!(view.drawn(), expected);
        assert_eq!(*session.oracle(), view.shown);
    }

    /// Tessellated as egui will, every face stays within its own bounds (plus the
    /// outline and anti-aliasing fringe), at every camera angle, edge-on included.
    #[test]
    fn faces_stay_within_their_bounds() {
        let rect = Rect::from_center_size(Pos2::ZERO, vec2(500.0, 500.0));
        let style = Style::default();
        let mut worst: f32 = 0.0;
        for (o, m, camera, proj) in views() {
            for q in project(&o, m, &camera, &proj, &style, rect, None) {
                let bounds = Rect::from_points(&q.points).expand(2.0);
                let mut t = Tessellator::new(1.0, TessellationOptions::default(), [1, 1], vec![]);
                for shape in shapes(std::slice::from_ref(&q), &style) {
                    let mut mesh = egui::Mesh::default();
                    t.tessellate_shape(shape, &mut mesh);
                    for v in &mesh.vertices {
                        worst = worst.max(bounds.distance_to_pos(v.pos));
                    }
                }
            }
        }
        assert!(worst == 0.0, "a vertex is {worst} px outside its face");
    }
}
