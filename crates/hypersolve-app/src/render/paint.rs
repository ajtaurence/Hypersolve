//! The paint view: the puzzle drawn with the colors of a painting, for describing a
//! state sticker by sticker.
//!
//! The painting is of physical stickers (by position and axis). The view can turn
//! the whole puzzle, to reach the cell drawn hidden (O): Ctrl-click brings a cell to
//! the middle, as in the twisting view. That only changes what is drawn where, not
//! the painting.

use eframe::egui::{self, Color32, CursorIcon, PointerButton, Sense, Shape, Stroke};
use hypersolve_core::geometry::{Face, SignedPerm, position_index, position_vector};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{N_STICKERS, Painting, sticker, sticker_side};

use super::geometry::{
    BLANK, Camera, Projection, Quad, StickerId, Style, pale, pick, project_with,
};
use super::gizmo;
use super::widget::{Controls, shapes};

/// What a click on the paint view does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    Color(Face),
    /// The colors of a solved puzzle.
    Solved,
    Erase,
}

/// How much a click paints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Area {
    #[default]
    Sticker,
    Piece,
    /// The eight stickers on one side.
    Cell,
    /// The eight pieces with a sticker there.
    Layer,
}

impl Area {
    /// Whether it can be all one color.
    pub fn can_be_one_color(self) -> bool {
        matches!(self, Area::Sticker | Area::Cell)
    }

    /// The stickers painted by a click on sticker `i`.
    fn around(self, i: usize) -> impl Iterator<Item = usize> {
        (0..N_STICKERS).filter(move |&j| match self {
            Area::Sticker => j == i,
            Area::Piece => j / 4 == i / 4,
            Area::Cell => sticker_side(j) == sticker_side(i),
            Area::Layer => (0..4).any(|a| sticker_side(j / 4 * 4 + a) == sticker_side(i)),
        })
    }
}

#[derive(Debug)]
pub struct PaintView {
    /// The whole-puzzle rotation the view is drawn in.
    frame: SignedPerm,
    quads: Vec<Quad>,
}

impl Default for PaintView {
    fn default() -> Self {
        PaintView {
            frame: SignedPerm::IDENTITY,
            quads: Vec::new(),
        }
    }
}

/// What the paint view shows and edits.
pub struct PaintSettings<'a> {
    pub camera: &'a mut Camera,
    pub projection: &'a Projection,
    pub style: &'a Style,
    pub controls: &'a Controls,
    pub brush: Brush,
    pub area: Area,
    /// Colors filled in because they are forced, drawn paler than painted ones.
    pub forced: &'a Painting,
    /// Positions to outline as wrong.
    pub problems: &'a [u8],
}

impl PaintView {
    /// The physical sticker drawn as `id` in the view's frame.
    fn sticker_of(&self, id: StickerId) -> usize {
        let p = position_index(self.frame.apply(position_vector(id.piece)));
        let dir = self.frame.apply(id.home.vector());
        sticker(p, dir.iter().position(|&x| x != 0).expect("a face"))
    }

    /// Turns the view by the whole-puzzle rotation `r` (of the cells as drawn): the
    /// sticker drawn on screen cell `c` is drawn on `r(c)` afterwards.
    fn turn(&mut self, r: SignedPerm) {
        self.frame = self.frame.compose(r.inverse());
    }

    /// The cell that isn't drawn.
    pub fn hidden(&self) -> Face {
        Face::from_vector(self.frame.apply(Face::O.vector())).expect("a cell")
    }

    /// Brings the hidden cell to the middle.
    pub fn show_hidden(&mut self) {
        let t = gizmo::recenter(Face::O).expect("it isn't in the middle");
        self.turn(t.rotation());
    }

    /// Draws `painting` and paints it where clicked.
    pub fn ui(&mut self, ui: &mut egui::Ui, painting: &mut Painting, view: PaintSettings<'_>) {
        let PaintSettings {
            camera,
            projection,
            style,
            controls,
            brush,
            area,
            forced,
            problems,
        } = view;
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if response.dragged() {
            camera.drag(response.drag_delta(), controls.orbit_speed.to_radians());
            ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                camera.zoom = (camera.zoom * (scroll * controls.zoom_speed).exp()).clamp(0.3, 4.0);
            }
        }

        let pointer = response.hover_pos().filter(|_| !response.dragged());
        let mods = ui.input(|i| i.modifiers);
        let hovered = pointer.and_then(|p| pick(&self.quads, p));
        if let Some(id) = hovered {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            let i = self.sticker_of(id);
            if response.clicked_by(PointerButton::Primary) && mods.command {
                // Turn the whole view so this sticker's cell is in the middle.
                if let Some(t) = gizmo::recenter(id.home) {
                    self.turn(t.rotation());
                }
            } else if response.clicked_by(PointerButton::Primary) {
                paint(painting, brush, area, i);
            } else if response.clicked_by(PointerButton::Secondary) {
                paint(painting, Brush::Erase, area, i);
            }
        }
        if response.double_clicked() && hovered.is_none() {
            *camera = Camera::default();
            self.frame = SignedPerm::IDENTITY;
        }

        let color = |id: StickerId| {
            let i = self.sticker_of(id);
            match (painting[i], forced[i]) {
                (Some(f), _) => style.colors[f as usize],
                (None, Some(f)) => pale(style.colors[f as usize]),
                (None, None) => BLANK,
            }
        };
        self.quads = project_with(
            &Oracle::SOLVED,
            None,
            camera,
            projection,
            style,
            rect,
            &color,
        );

        let painter = ui.painter_at(rect);
        painter.extend(shapes(&self.quads, style));
        // Wrong pieces in red, and what a click would paint.
        let bad = Stroke::new(2.5, Color32::from_rgb(230, 60, 60));
        for q in &self.quads {
            let p = (self.sticker_of(q.sticker) / 4) as u8;
            if problems.contains(&p) {
                outline(&painter, q, bad);
            }
        }
        if let Some(id) = hovered {
            let hover = Stroke::new(2.0, ui.visuals().strong_text_color());
            let on = area.around(self.sticker_of(id)).collect::<Vec<_>>();
            for q in &self.quads {
                if on.contains(&self.sticker_of(q.sticker)) {
                    outline(&painter, q, hover);
                }
            }
        }
    }
}

fn paint(painting: &mut Painting, brush: Brush, area: Area, at: usize) {
    for i in area.around(at) {
        painting[i] = match brush {
            Brush::Color(f) => Some(f),
            Brush::Solved => Some(sticker_side(i)),
            Brush::Erase => None,
        };
    }
}

fn outline(painter: &egui::Painter, q: &Quad, stroke: Stroke) {
    for i in 0..4 {
        painter.add(Shape::line_segment(
            [q.points[i], q.points[(i + 1) % 4]],
            stroke,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every physical sticker is drawn exactly once, in any frame: so every one can
    /// be painted, given a turn to bring the O cell into view.
    #[test]
    fn every_frame_maps_stickers_one_to_one() {
        for &frame in SignedPerm::rotations() {
            let view = PaintView {
                frame,
                ..PaintView::default()
            };
            let mut seen = [false; N_STICKERS];
            for piece in 0..16u8 {
                let v = position_vector(piece);
                for a in 0..4 {
                    let mut n = [0; 4];
                    n[a] = v[a];
                    let id = StickerId {
                        piece,
                        home: Face::from_vector(n).unwrap(),
                    };
                    let i = view.sticker_of(id);
                    assert!(!seen[i]);
                    seen[i] = true;
                    // The sticker drawn is on the cell the frame turned it to.
                    assert_eq!(
                        sticker_side(i),
                        Face::from_vector(frame.apply(id.home.vector())).unwrap()
                    );
                }
            }
        }
    }

    #[test]
    fn a_click_paints_a_sticker_a_piece_or_a_cell() {
        let solved = Oracle::SOLVED.stickers();
        for (area, n) in [
            (Area::Sticker, 1),
            (Area::Piece, 4),
            (Area::Cell, 8),
            (Area::Layer, 32),
        ] {
            let mut painting = [None; N_STICKERS];
            paint(&mut painting, Brush::Solved, area, 21);
            assert_eq!(painting.iter().flatten().count(), n);
            for (i, c) in painting.iter().enumerate() {
                assert!(c.is_none_or(|c| c == solved[i]));
            }
            paint(&mut painting, Brush::Erase, area, 21);
            assert_eq!(painting, [None; N_STICKERS]);
        }
    }

    /// Clicks through egui as the app does: left-click paints the sticker under
    /// the pointer with the brush, right-click clears it.
    #[test]
    fn clicks_paint_and_clear() {
        use eframe::egui::{Event, Modifiers, Pos2, RawInput, Rect, vec2};
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0));
        let mut view = PaintView::default();
        let mut painting = [None; N_STICKERS];
        let forced = [None; N_STICKERS];
        let (mut camera, proj, style, controls) = (
            Camera::default(),
            Projection::default(),
            Style::default(),
            Controls::default(),
        );
        let mut frame = |events: Vec<Event>,
                         modifiers: Modifiers,
                         painting: &mut Painting,
                         view: &mut PaintView| {
            let mut events = events;
            events.insert(0, Event::ModifiersChanged(modifiers));
            let input = RawInput {
                screen_rect: Some(screen),
                events,
                ..RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                view.ui(
                    ui,
                    painting,
                    PaintSettings {
                        camera: &mut camera,
                        projection: &proj,
                        style: &style,
                        controls: &controls,
                        brush: Brush::Color(Face::B),
                        area: Area::Sticker,
                        forced: &forced,
                        problems: &[],
                    },
                );
            });
            out.textures_delta.clear();
        };
        let none = Modifiers::NONE;
        frame(Vec::new(), none, &mut painting, &mut view);
        // The middle of the frontmost face of some sticker.
        let q = view.quads.last().expect("something is drawn").clone();
        let target = view.sticker_of(q.sticker);
        let pos = q
            .points
            .iter()
            .fold(Pos2::ZERO, |a, p| a + p.to_vec2() / 4.0);
        let click = |pos, button, modifiers| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                },
                Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers,
                },
            ]
        };
        frame(
            vec![Event::PointerMoved(pos)],
            none,
            &mut painting,
            &mut view,
        );
        frame(
            click(pos, PointerButton::Primary, none),
            none,
            &mut painting,
            &mut view,
        );
        assert_eq!(painting[target], Some(Face::B));
        assert_eq!(painting.iter().filter(|c| c.is_some()).count(), 1);
        frame(
            click(pos, PointerButton::Secondary, none),
            none,
            &mut painting,
            &mut view,
        );
        assert!(painting.iter().all(Option::is_none));

        // Ctrl-click brings the clicked sticker's cell to the middle (I).
        let ctrl = Modifiers::COMMAND;
        let side = view
            .quads
            .iter()
            .rev()
            .find(|q| q.sticker.home != Face::I)
            .unwrap()
            .clone();
        let at = side
            .points
            .iter()
            .fold(Pos2::ZERO, |a, p| a + p.to_vec2() / 4.0);
        let clicked = view.sticker_of(side.sticker);
        frame(
            click(at, PointerButton::Primary, ctrl),
            ctrl,
            &mut painting,
            &mut view,
        );
        let now = view
            .quads
            .iter()
            .find(|q| view.sticker_of(q.sticker) == clicked)
            .map(|q| q.sticker.home);
        assert_eq!(now, Some(Face::I));
        assert!(painting.iter().all(Option::is_none));

        // What is hidden can be brought there too.
        let hidden = view.hidden();
        let drawn = |view: &PaintView, side: Face| {
            let mut on = view.quads.iter().filter(|q| {
                let i = view.sticker_of(q.sticker);
                sticker_side(i) == side
            });
            on.next().map(|q| q.sticker.home)
        };
        assert_eq!(drawn(&view, hidden), None);
        view.show_hidden();
        frame(Vec::new(), none, &mut painting, &mut view);
        assert_eq!(drawn(&view, hidden), Some(Face::I));
    }
}
