//! The paint view: the puzzle drawn with the colors of a painting, for describing a
//! state sticker by sticker.
//!
//! The painting is of physical stickers (by position and axis). The view can turn
//! the whole puzzle, to reach the cell drawn hidden (O): Ctrl-click brings a cell to
//! the middle, as in the twisting view. That only changes what is drawn where, not
//! the painting.

use std::collections::VecDeque;

use eframe::egui::{self, Color32, CursorIcon, PointerButton, Sense, Stroke};
use hypersolve_core::stickers::{N_STICKERS, Painting, sticker_side};
use hypersolve_core::{Face, Puzzle, Twist};

use super::geometry::{Camera, Look, Motion, Projector, Quad, pick, project, sticker_cell};
use super::gizmo;
use super::widget::{View, ease, outline, shapes, steer};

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
    /// The painted puzzle, turned as a whole.
    held: Puzzle,
    /// The last turns of it, which are still to be animated, and how far through the first.
    turns: VecDeque<Twist>,
    progress: f32,
    quads: Vec<Quad>,
}

impl Default for PaintView {
    fn default() -> Self {
        PaintView {
            held: Puzzle::SOLVED,
            turns: VecDeque::new(),
            progress: 0.0,
            quads: Vec::new(),
        }
    }
}

/// What a click paints, and what to show besides the painting.
pub struct PaintOptions<'a> {
    pub brush: Brush,
    pub area: Area,
    /// Colors filled in because they are forced, drawn paler than painted ones.
    pub forced: &'a Painting,
    /// Positions to outline as wrong.
    pub problems: &'a [u8],
}

impl PaintView {
    /// The cell that isn't drawn.
    pub fn hidden(&self) -> Face {
        let mut stickers = 0..N_STICKERS;
        let i = stickers.find(|&i| sticker_cell(&self.held, i) == Face::O);
        sticker_side(i.expect("something is there"))
    }

    /// Brings the hidden cell to the middle.
    pub fn show_hidden(&mut self) {
        self.bring_to_middle(Face::O);
    }

    /// Turns the view so that what is drawn on `cell` is in the middle.
    fn bring_to_middle(&mut self, cell: Face) {
        if let Some(t) = gizmo::recenter(cell) {
            self.held.twist(t);
            self.turns.push_back(t);
        }
    }

    /// Draws `painting` and paints it where clicked.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        painting: &mut Painting,
        view: View<'_>,
        options: PaintOptions<'_>,
    ) {
        let View {
            camera,
            projection,
            style,
            controls,
        } = view;
        let PaintOptions {
            brush,
            area,
            forced,
            problems,
        } = options;
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        steer(camera, ui, &response, controls);
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
        }

        let pointer = response.hover_pos().filter(|_| !response.dragged());
        let mods = ui.input(|i| i.modifiers);
        let hovered = pointer.and_then(|p| pick(&self.quads, p));
        if let Some(i) = hovered {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            if response.clicked_by(PointerButton::Primary) && mods.command {
                // Turn the whole view so this sticker's cell is in the middle.
                self.bring_to_middle(sticker_cell(&self.held, i));
            } else if response.clicked_by(PointerButton::Primary) {
                paint(painting, brush, area, i);
            } else if response.clicked_by(PointerButton::Secondary) {
                paint(painting, Brush::Erase, area, i);
            }
        }
        if response.double_clicked() && hovered.is_none() {
            *camera = Camera::default();
            self.held = Puzzle::SOLVED;
            self.turns.clear();
        }

        let look = Look {
            painting: std::array::from_fn(|i| painting[i].or(forced[i])),
            pale: painting.map(|c| c.is_none()),
        };
        let projector = Projector::new(camera, projection, rect);
        if !self.turns.is_empty() {
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            self.progress += dt / controls.twist_seconds.max(0.01);
            if self.progress >= 1.0 {
                self.turns.pop_front();
                self.progress = 0.0;
            }
            ui.ctx().request_repaint();
        }
        let mut from = self.held;
        for t in self.turns.iter().rev() {
            from.twist(t.inverse());
        }
        let motion = self.turns.front();
        let motion = motion.map(|&t| Motion::of_twist(t, ease(self.progress)));
        self.quads = project(&from, motion, &projector, style, Some(&look));

        let painter = ui.painter_at(rect);
        painter.extend(shapes(&self.quads, style));
        // Wrong pieces in red, and what a click would paint.
        let bad = Stroke::new(2.5, Color32::from_rgb(230, 60, 60));
        for q in &self.quads {
            if problems.contains(&((q.sticker / 4) as u8)) {
                painter.extend(outline(&q.points, bad));
            }
        }
        if let Some(i) = hovered {
            let hover = Stroke::new(2.0, ui.visuals().strong_text_color());
            let on = area.around(i).collect::<Vec<_>>();
            for q in &self.quads {
                if on.contains(&q.sticker) {
                    painter.extend(outline(&q.points, hover));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::geometry::{Projection, Style};
    use crate::render::widget::Controls;

    #[test]
    fn a_click_paints_a_sticker_a_piece_or_a_cell() {
        let solved = Puzzle::SOLVED.stickers();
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
                    View {
                        camera: &mut camera,
                        projection: &proj,
                        style: &style,
                        controls: &controls,
                    },
                    PaintOptions {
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
        let target = q.sticker;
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
            .find(|q| sticker_cell(&view.held, q.sticker) != Face::I)
            .unwrap()
            .clone();
        let at = side
            .points
            .iter()
            .fold(Pos2::ZERO, |a, p| a + p.to_vec2() / 4.0);
        let clicked = side.sticker;
        frame(
            click(at, PointerButton::Primary, ctrl),
            ctrl,
            &mut painting,
            &mut view,
        );
        assert_eq!(view.turns.len(), 1);
        view.turns.clear();
        frame(Vec::new(), none, &mut painting, &mut view);
        let now = view
            .quads
            .iter()
            .find(|q| q.sticker == clicked)
            .map(|q| sticker_cell(&view.held, q.sticker));
        assert_eq!(now, Some(Face::I));
        assert!(painting.iter().all(Option::is_none));

        // What is hidden can be brought there too.
        let hidden = view.hidden();
        let drawn = |view: &PaintView, side: Face| {
            let mut on = view.quads.iter().filter(|q| {
                let i = q.sticker;
                sticker_side(i) == side
            });
            on.next().map(|q| sticker_cell(&view.held, q.sticker))
        };
        assert_eq!(drawn(&view, hidden), None);
        view.show_hidden();
        view.turns.clear();
        frame(Vec::new(), none, &mut painting, &mut view);
        assert_eq!(drawn(&view, hidden), Some(Face::I));
    }
}
