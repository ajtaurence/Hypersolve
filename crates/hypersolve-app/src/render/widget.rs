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
//! at the end and the camera is turned back by it, so nothing on screen jumps.
//! Until the next twist, further turns amend that one rotation, and turning back
//! removes it. So turning it halfway about its own U-D axis and twisting the cell now on
//! the right records `xz2 RU`: the twists say what was turned as the user saw it. Ctrl-click
//! turns the camera too, so it is recorded at once.
//!
//! With twists after the caret, turning the camera is only looking around, and leaves them
//! as they are. The next twist takes their place, after the camera's turn. Going along the
//! timeline past a rotation straightens the camera ([`PuzzleView::straighten`]).
//!
//! The camera's 4D part is [`PuzzleView`]'s `base`, one of the 192 rotations; its 3D
//! part is the shared [`Camera`]'s orbit. The view draws the puzzle turned by
//! `base`, and works in those drawn coordinates; twists are turned back into
//! physical ones as they are recorded.

use std::collections::VecDeque;

use eframe::egui::{self, Color32, CursorIcon, PointerButton, Pos2, Sense, Shape, Stroke};
use hypersolve_core::Puzzle;
use hypersolve_core::moves::rotation_twists;
use hypersolve_core::{Face, Handle, SignedPerm, Twist};
use serde::{Deserialize, Serialize};

use super::geometry::{
    Camera, Look, Motion, Projection, Projector, Quad, Quat, Style, pick, project, sticker_cell,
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

/// Eases an animation in and out, `t` of the way through (0..1).
pub fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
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
    shown: Puzzle,
    /// The camera's 4D part: the puzzle is drawn turned by this. `base` is after
    /// the queued steps, `shown_base` before them.
    base: SignedPerm,
    shown_base: SignedPerm,
    queue: VecDeque<Step>,
    /// The rotation last recorded from the camera, while it can still change.
    live: Option<Live>,
    /// Whether the camera is on its way to the nearest straight view.
    straightening: bool,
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
            shown: Puzzle::SOLVED,
            base: SignedPerm::IDENTITY,
            shown_base: SignedPerm::IDENTITY,
            queue: VecDeque::new(),
            live: None,
            straightening: false,
            progress: 0.0,
            cell: None,
            quads: Vec::new(),
            gizmo: Vec::new(),
        }
    }
}

/// How to show a puzzle: settings, borrowed together.
pub struct View<'a> {
    pub camera: &'a mut Camera,
    pub projection: &'a Projection,
    pub style: &'a Style,
    pub controls: &'a Controls,
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    /// A face of the gizmo of a cell.
    Gizmo(Handle),
    /// A sticker on a cell (its gizmo isn't under the pointer).
    Cell(Face),
}

impl PuzzleView {
    /// Takes new twists from the session; if the session changed some other way
    /// (a new session, a scramble), jumps straight to it.
    fn sync(&mut self, session: &mut Session) {
        self.take(session, 0);
        self.straightening |= session.take_turned();
        let mut end = self.shown;
        for step in &self.queue {
            if let Step::Twist { twist, .. } = *step {
                end.twist(twist);
            }
        }
        if end != *session.puzzle() {
            self.shown = *session.puzzle();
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

    /// Finishes every queued step at once, and leaves the camera where it is.
    pub fn finish_all(&mut self) {
        self.straightening = false;
        while let Some(step) = self.queue.pop_front() {
            self.finish(step);
        }
        self.progress = 0.0;
    }

    /// The state as drawn: `shown` turned by the camera's 4D part.
    fn drawn(&self) -> Puzzle {
        self.shown.rotated(self.shown_base)
    }

    /// Turns the camera on towards how it is by default, or that and the whole-puzzle
    /// rotation nearest to how it is now. (Nearly halfway, the one that leaves nothing to
    /// record.)
    fn straighten(&mut self, camera: &mut Camera, dt: f32, controls: &Controls) {
        let nearest = nearest_rotation(camera, self.base);
        let turn = Quat::of(nearest.compose(self.base.inverse()));
        let goal = turn.map_or(camera.orbit, |t| Camera::default().orbit.after(t));
        // Most of the way in the time of a twist.
        let part = 1.0 - (-3.0 * dt / controls.twist_seconds.max(0.01)).exp();
        camera.orbit = camera.orbit.toward(goal, part);
        self.straightening = camera.orbit != goal;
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
            None => session.push(&twists),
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

    /// Records the twist `drawn` (in drawn coordinates), after the camera's turn. That is part
    /// of the same edit if they take the place of other twists.
    fn record(&mut self, session: &mut Session, drawn: Twist, camera: &Camera) {
        if session.can_step_forward() {
            self.sync(session);
        } else {
            self.follow_camera(session, camera);
        }
        let turn = nearest_rotation(camera, self.base);
        self.base = self.base.compose(turn.inverse());
        let mut twists = rotation_twists(turn);
        let held = twists.len();
        twists.push(drawn.conjugated(self.base.inverse()));
        session.push(&twists);
        self.take(session, held);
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
        if let Some(handle) = gizmo::pick(&self.gizmo, p) {
            return Some(Target::Gizmo(handle));
        }
        pick(&self.quads, p).map(|i| Target::Cell(sticker_cell(&self.drawn(), i)))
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
            Target::Gizmo(handle) => handle.cell(),
            Target::Cell(cell) => cell,
        };
        if mods.command && button == PointerButton::Primary {
            return gizmo::recenter(cell).map(Click::View);
        }
        let Target::Gizmo(handle) = target else {
            return None;
        };
        let (inverse, double) = match button {
            PointerButton::Primary => (!controls.left_click_clockwise, false),
            PointerButton::Secondary => (controls.left_click_clockwise, false),
            PointerButton::Middle => (false, true),
            _ => return None,
        };
        let twist = gizmo::twist(handle, inverse, double);
        Some(Click::Twist(if mods.shift { twist.whole() } else { twist }))
    }

    /// Shows the session's puzzle, with the colors of `look` in place of a solved puzzle's. If
    /// `editable`, clicks twist it; otherwise there is no gizmo.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        view: View<'_>,
        editable: bool,
        look: Option<&Look>,
    ) {
        let View {
            camera,
            projection,
            style,
            controls,
        } = view;
        self.sync(session);
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());

        steer(camera, ui, &response, controls);
        // Twists after the caret stay as they are while only looking around.
        let recording = editable && !session.can_step_forward();
        if !recording {
            self.live = None;
        }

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
                        if recording {
                            self.follow_camera(session, camera);
                        }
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
        if response.dragged() {
            self.straightening = false;
            if recording {
                self.follow_camera(session, camera);
            }
        }
        // The gizmo follows the cell under the pointer, and stays while the pointer
        // is on it (even over another cell's stickers).
        self.cell = match target {
            Some(Target::Gizmo(handle)) => Some(handle.cell()),
            Some(Target::Cell(cell)) => Some(cell),
            None => None,
        };
        let hovered = match target {
            Some(Target::Gizmo(handle)) => Some(handle),
            _ => None,
        };
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
        } else if hovered.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let dt = ui.input(|i| i.stable_dt).min(0.1);
        self.advance(dt, controls);
        if self.straightening {
            self.straighten(camera, dt, controls);
        }
        let motion = self.queue.front().map(|&step| {
            let t = match step {
                Step::Twist { twist, .. } => twist.conjugated(self.shown_base),
                Step::View(t) => t,
            };
            Motion::of_twist(t, ease(self.progress))
        });
        let drawn = self.drawn();
        if motion.is_some() || self.straightening {
            ui.ctx().request_repaint();
        }
        let projector = Projector::new(camera, projection, rect);
        self.quads = project(&drawn, motion, &projector, style, look);
        let painter = ui.painter_at(rect);
        painter.extend(shapes(&self.quads, style));

        self.gizmo = match self.cell {
            Some(cell) if cell != Face::O => {
                gizmo::elements(cell, &projector, projection.cell_scale, controls.gizmo_size)
            }
            _ => Vec::new(),
        };
        painter.extend(gizmo_shapes(&self.gizmo, hovered, controls));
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
fn gizmo_shapes(elements: &[Element], hovered: Option<Handle>, controls: &Controls) -> Vec<Shape> {
    let base = controls.gizmo_opacity.clamp(0.0, 1.0);
    let mut out = Vec::new();
    for e in elements {
        let strength = if Some(e.handle) == hovered {
            (base * 2.5).min(0.9)
        } else {
            base
        };
        let alpha = (strength * 255.0).round() as u8;
        out.push(filled(&e.points, Color32::from_white_alpha(alpha)));
        let edge = Stroke::new(1.0, Color32::from_white_alpha(alpha.saturating_add(40)));
        out.extend(outline(&e.points, edge));
    }
    out
}

/// A convex polygon, filled.
///
/// egui's polygon outlines and anti-aliased fills join edges with unlimited miters,
/// so a face seen nearly edge-on (a sliver with corners of a fraction of a degree)
/// throws spikes hundreds of pixels long. So each face is filled as a plain
/// mesh, and outlined with separate line segments, which have no joins.
fn filled(points: &[Pos2], fill: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    for &p in points {
        mesh.colored_vertex(p, fill);
    }
    for i in 1..points.len() as u32 - 1 {
        mesh.add_triangle(0, i, i + 1);
    }
    Shape::mesh(mesh)
}

/// The edges of a polygon.
pub fn outline(points: &[Pos2], stroke: Stroke) -> impl Iterator<Item = Shape> {
    let next = points.iter().cycle().skip(1);
    let edges = points.iter().zip(next);
    edges.map(move |(&a, &b)| Shape::line_segment([a, b], stroke))
}

/// The shapes to paint `quads`, in order.
pub fn shapes(quads: &[Quad], style: &Style) -> Vec<Shape> {
    let alpha = (style.outline_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let stroke = Stroke::new(style.outline_width, egui::Color32::from_black_alpha(alpha));
    let outlined = style.outline_width > 0.0 && alpha > 0;
    let mut out = Vec::with_capacity(quads.len() * 5);
    for q in quads {
        out.push(filled(&q.points, q.fill));
        if outlined {
            out.extend(outline(&q.points, stroke));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(*session.puzzle(), view.shown);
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
            assert_eq!(*session.puzzle(), view.shown);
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

    /// In the middle of a sequence the camera only looks around, until a twist takes the
    /// place of what follows.
    #[test]
    fn a_twist_in_the_middle_records_the_camera_with_it() {
        let (mut view, mut session) = (PuzzleView::default(), Session::default());
        let mut camera = Camera::default();
        session.push(&parse_sequence("RU IF UF").unwrap());
        session.jump(1);
        view.sync(&mut session);
        spin(&mut camera, std::f32::consts::PI);
        record_checked(&mut view, &mut session, tw("LU"), &camera);
        assert_eq!(format_twists(session.timeline()), "RU xz2 RU");
        session.undo();
        assert_eq!(format_twists(session.timeline()), "RU IF UF");
        assert_eq!(session.cursor(), 1);
    }

    /// Going past a rotation brings the camera to the nearest straight view.
    #[test]
    fn the_camera_straightens() {
        let controls = Controls::default();
        for angle in [0.4, -0.7, 1.4, 3.3] {
            let (mut view, mut session) = (PuzzleView::default(), Session::default());
            let mut camera = Camera::default();
            spin(&mut camera, angle);
            view.follow_camera(&mut session, &camera);
            view.record(&mut session, tw("RU"), &camera);
            view.finish_all();
            assert!(!view.straightening);
            session.jump(0);
            view.sync(&mut session);
            assert_eq!(view.straightening, angle.abs() > 1.0);
            let mut frames = 0;
            view.straightening = true;
            while view.straightening {
                view.straighten(&mut camera, 0.016, &controls);
                frames += 1;
            }
            assert!(frames < 60, "{frames}");
            // As the default camera shows it, and there is nothing to record.
            let turn = Quat::of(view.base).expect("it was turned in 3D");
            let shown = camera.orbit.after(turn).columns();
            let default = Camera::default().orbit.columns();
            for (a, b) in shown.iter().flatten().zip(default.iter().flatten()) {
                assert!((a - b).abs() < 1e-4, "{angle}");
            }
            view.follow_camera(&mut session, &camera);
            assert_eq!(session.timeline().len(), 1 + usize::from(angle.abs() > 1.0));
        }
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
        assert_eq!(*session.puzzle(), view.shown);
    }

    /// Tessellated as egui will, every face stays within its own bounds (plus the
    /// outline and anti-aliasing fringe), at every camera angle, edge-on included.
    #[test]
    fn faces_stay_within_their_bounds() {
        let rect = Rect::from_center_size(Pos2::ZERO, vec2(500.0, 500.0));
        let style = Style::default();
        let mut worst: f32 = 0.0;
        for (o, m, camera, proj) in views() {
            let projector = Projector::new(&camera, &proj, rect);
            for q in project(&o, m, &projector, &style, None) {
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
