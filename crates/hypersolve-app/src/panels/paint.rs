//! The paint editor, shown in the middle for a painted end of the problem: a palette, the
//! painted puzzle, and how far the painting is from a state.

use eframe::egui::{self, Color32, RichText, Stroke, vec2};
use hypersolve_core::Face;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::Painting;

use crate::problem::deduced;
use crate::render::geometry::{Camera, Projection, Style};
use crate::render::paint::{Brush, PaintSettings, PaintView};
use crate::render::widget::Controls;

#[derive(Debug)]
pub struct PaintPanel {
    brush: Brush,
    view: PaintView,
}

impl Default for PaintPanel {
    fn default() -> Self {
        PaintPanel {
            brush: Brush::Color(Face::R),
            view: PaintView::default(),
        }
    }
}

/// The view settings the editor borrows.
pub struct ViewParts<'a> {
    pub camera: &'a mut Camera,
    pub projection: &'a Projection,
    pub style: &'a Style,
    pub controls: &'a Controls,
}

impl PaintPanel {
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        painting: &mut Painting,
        live_fill: &mut bool,
        view: ViewParts<'_>,
    ) {
        self.keys(ui);
        let deduction = deduced(painting);
        let painted = painting.iter().filter(|c| c.is_some()).count();
        let forced = deduction
            .colors
            .iter()
            .zip(painting.iter())
            .filter(|(d, p)| d.is_some() && p.is_none())
            .count();

        ui.horizontal_wrapped(|ui| {
            for f in Face::ALL {
                let color = view.style.colors[f as usize];
                let text = RichText::new(f.symbol().to_string())
                    .strong()
                    .color(contrast(color));
                let selected = self.brush == Brush::Color(f);
                let button = egui::Button::new(text)
                    .fill(color)
                    .min_size(vec2(30.0, 26.0))
                    .stroke(selection_stroke(ui, selected));
                if ui
                    .add(button)
                    .on_hover_text(format!("Key {}", f.symbol()))
                    .clicked()
                {
                    self.brush = Brush::Color(f);
                }
            }
            let erase = egui::Button::new("Erase")
                .min_size(vec2(0.0, 26.0))
                .stroke(selection_stroke(ui, self.brush == Brush::Erase));
            if ui
                .add(erase)
                .on_hover_text("Key E (or right-click a sticker)")
                .clicked()
            {
                self.brush = Brush::Erase;
            }
            ui.separator();
            ui.checkbox(live_fill, "Show forced colors")
                .on_hover_text("Colors the painted ones leave no choice for, shown pale");
            if ui
                .add_enabled(forced > 0, egui::Button::new("Fill in forced"))
                .clicked()
            {
                *painting = deduction.colors;
            }
            ui.separator();
            if ui.button("Solved").clicked() {
                *painting = Oracle::SOLVED.stickers().map(Some);
            }
            if ui
                .add_enabled(painted > 0, egui::Button::new("Clear"))
                .clicked()
            {
                *painting = [None; 64];
            }
        });

        let deduction = deduced(painting);
        let left = deduction.colors.iter().filter(|c| c.is_none()).count();
        ui.horizontal(|ui| {
            ui.label(format!("{painted} painted"));
            if forced > 0 {
                ui.label(format!("· {forced} forced"));
            }
            match &deduction.problem {
                Some(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("· {e}"));
                }
                None if left == 0 => {
                    ui.colored_label(Color32::from_rgb(80, 200, 120), "· a complete state");
                }
                None => {
                    ui.label(format!("· {left} left"));
                }
            }
            if !deduction.exact {
                ui.weak("(not every forced color found yet)");
            }
        });
        ui.weak("Ctrl-click: bring a cell to the middle");

        let blank = [None; 64];
        let problems = deduction
            .problem
            .as_ref()
            .map(|e| e.positions())
            .unwrap_or_default();
        self.view.ui(
            ui,
            painting,
            PaintSettings {
                camera: view.camera,
                projection: view.projection,
                style: view.style,
                controls: view.controls,
                brush: self.brush,
                forced: if *live_fill {
                    &deduction.colors
                } else {
                    &blank
                },
                problems: &problems,
            },
        );
    }

    /// Letter keys pick colors; E erases.
    fn keys(&mut self, ui: &egui::Ui) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        ui.input(|i| {
            for e in &i.events {
                if let egui::Event::Text(t) = e {
                    let mut chars = t.chars();
                    if let (Some(c), None) = (chars.next(), chars.next()) {
                        let c = c.to_ascii_uppercase();
                        if c == 'E' {
                            self.brush = Brush::Erase;
                        } else if let Some(f) = Face::from_symbol(c) {
                            self.brush = Brush::Color(f);
                        }
                    }
                }
            }
        });
    }
}

fn selection_stroke(ui: &egui::Ui, selected: bool) -> Stroke {
    if selected {
        Stroke::new(2.5, ui.visuals().strong_text_color())
    } else {
        Stroke::NONE
    }
}

/// Black or white, whichever reads better on `c`.
fn contrast(c: Color32) -> Color32 {
    let l = 0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b());
    if l > 150.0 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}
