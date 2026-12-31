//! The paint editor, shown in the middle for a painted end of the problem: a palette, the
//! painted puzzle, and how far the painting is from a state.

use eframe::egui::{self, Color32, RichText, Stroke, vec2};
use hypersolve_core::Face;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{Deduction, Painting, sticker_side};

use crate::panels::ends::End;
use crate::problem::deduced;
use crate::render::geometry::{Camera, Projection, Style};
use crate::render::paint::{Area, Brush, PaintSettings, PaintView};
use crate::render::widget::Controls;

#[derive(Debug)]
pub struct PaintPanel {
    brush: Brush,
    area: Area,
    view: PaintView,
    /// Of each end.
    edits: [Edits; 2],
}

/// What can be undone and redone.
#[derive(Debug, Default)]
struct Edits {
    before: Vec<Painting>,
    after: Vec<Painting>,
    /// The painting last seen, to notice changes from elsewhere.
    last: Option<Painting>,
}

/// More than anyone goes back.
const MOST_EDITS: usize = 1000;

impl Edits {
    /// Notes what the painting is now.
    fn see(&mut self, painting: &Painting) {
        if let Some(last) = self.last.replace(*painting)
            && last != *painting
        {
            self.after.clear();
            self.before.push(last);
            if self.before.len() > MOST_EDITS {
                self.before.remove(0);
            }
        }
    }

    fn undo(&mut self, painting: &mut Painting) {
        if let Some(p) = self.before.pop() {
            self.after.push(std::mem::replace(painting, p));
            self.last = Some(p);
        }
    }

    fn redo(&mut self, painting: &mut Painting) {
        if let Some(p) = self.after.pop() {
            self.before.push(std::mem::replace(painting, p));
            self.last = Some(p);
        }
    }
}

impl Default for PaintPanel {
    fn default() -> Self {
        PaintPanel {
            brush: Brush::Color(Face::R),
            area: Area::default(),
            view: PaintView::default(),
            edits: Default::default(),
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
    /// Follows the ends when they are swapped.
    pub fn swap(&mut self) {
        self.edits.swap(0, 1);
    }

    /// Paints `end`. `other` is the name of the other one and what it looks like.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        end: End,
        other: (&str, Option<Painting>),
        painting: &mut Painting,
        live_fill: &mut bool,
        view: ViewParts<'_>,
    ) {
        let before = *painting;
        self.edits[end as usize].see(painting);
        self.keys(ui, end, painting);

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
                    self.pick(Brush::Color(f));
                }
            }
            for (brush, name, help) in [
                (
                    Brush::Solved,
                    "As solved",
                    "Paint stickers the colors they have on a solved puzzle. Key S",
                ),
                (Brush::Erase, "Erase", "Key E (or right-click)"),
            ] {
                let button = egui::Button::new(name)
                    .min_size(vec2(0.0, 26.0))
                    .stroke(selection_stroke(ui, self.brush == brush));
                if ui.add(button).on_hover_text(help).clicked() {
                    self.pick(brush);
                }
            }
            ui.separator();
            ui.label("Click paints a");
            for (area, name) in [
                (Area::Sticker, "sticker"),
                (Area::Piece, "piece"),
                (Area::Cell, "cell"),
                (Area::Layer, "layer"),
            ] {
                let label = ui.selectable_label(self.area == area, name);
                let label = match area {
                    Area::Cell => label.on_hover_text("The eight stickers on one cell"),
                    Area::Layer => label.on_hover_text("The eight pieces of one cell"),
                    _ => label,
                };
                if label.clicked() {
                    self.area = area;
                    if !area.can_be_one_color() && matches!(self.brush, Brush::Color(_)) {
                        self.brush = Brush::Solved;
                    }
                }
            }
        });
        let deduction = deduced(painting);
        let forced = count_forced(&deduction, painting);
        ui.horizontal_wrapped(|ui| {
            let edits = &mut self.edits[end as usize];
            for (on, name, keys, edit) in [
                (
                    !edits.before.is_empty(),
                    "Undo",
                    "Ctrl+Z",
                    Edits::undo as fn(&mut _, &mut _),
                ),
                (!edits.after.is_empty(), "Redo", "Ctrl+Shift+Z", Edits::redo),
            ] {
                let button = ui.add_enabled(on, egui::Button::new(name));
                if button.on_hover_text(keys).clicked() {
                    edit(edits, painting);
                }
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
            if ui.button("Paint all as solved").clicked() {
                *painting = Oracle::SOLVED.stickers().map(Some);
            }
            let (name, look) = other;
            if ui
                .add_enabled(look.is_some(), egui::Button::new(format!("Copy {name}")))
                .on_hover_text(format!("Paint what {name} looks like"))
                .clicked()
                && let Some(look) = look
            {
                *painting = look;
            }
            let any = painting.iter().any(Option::is_some);
            if ui
                .add_enabled(any, egui::Button::new("Erase all"))
                .clicked()
            {
                *painting = [None; 64];
            }
        });

        let deduction = deduced(painting);
        let forced = count_forced(&deduction, painting);
        let painted = painting.iter().filter(|c| c.is_some()).count();
        let left = deduction.colors.iter().filter(|c| c.is_none()).count();
        ui.horizontal_wrapped(|ui| {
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
                None if left < painting.len() => {
                    ui.label(format!("· {left} blank, which can be any color"));
                }
                None => {
                    ui.label("· Paint what matters. The rest can be any color.");
                }
            }
            if !deduction.exact {
                ui.weak("(not every forced color found yet)");
            }
        });
        ui.horizontal(|ui| {
            let hidden = self.view.hidden();
            let n = (0..painting.len())
                .filter(|&i| painting[i].is_some() && sticker_side(i) == hidden)
                .count();
            if ui
                .button(format!("Bring {} to the middle", hidden.symbol()))
                .on_hover_text("It is hidden. Ctrl-click does the same for any other cell.")
                .clicked()
            {
                self.view.show_hidden();
            }
            if n > 0 {
                ui.label(format!(
                    "{n} painted on {}, which is hidden",
                    hidden.symbol()
                ));
            }
        });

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
                area: self.area,
                forced: if *live_fill {
                    &deduction.colors
                } else {
                    &blank
                },
                problems: &problems,
            },
        );
        self.edits[end as usize].see(painting);
        if *painting != before {
            // What is said about it above, and in the results, is from before.
            ui.ctx().request_repaint();
        }
    }

    fn pick(&mut self, brush: Brush) {
        self.brush = brush;
        if !self.area.can_be_one_color() && matches!(brush, Brush::Color(_)) {
            // No piece is all one color.
            self.area = Area::Sticker;
        }
    }

    /// Letter keys pick colors; S is as solved, and E erases.
    fn keys(&mut self, ui: &egui::Ui, end: End, painting: &mut Painting) {
        use egui::{Key, Modifiers as M};
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo) = ui.input_mut(|i| {
            let redo =
                i.consume_key(M::COMMAND | M::SHIFT, Key::Z) || i.consume_key(M::COMMAND, Key::Y);
            (i.consume_key(M::COMMAND, Key::Z), redo)
        });
        let edits = &mut self.edits[end as usize];
        if undo {
            edits.undo(painting);
        }
        if redo {
            edits.redo(painting);
        }
        ui.input(|i| {
            for e in &i.events {
                if let egui::Event::Text(t) = e {
                    let mut chars = t.chars();
                    if let (Some(c), None) = (chars.next(), chars.next()) {
                        let c = c.to_ascii_uppercase();
                        if c == 'E' {
                            self.pick(Brush::Erase);
                        } else if c == 'S' {
                            self.pick(Brush::Solved);
                        } else if let Some(f) = Face::from_symbol(c) {
                            self.pick(Brush::Color(f));
                        }
                    }
                }
            }
        });
    }
}

/// Stickers that aren't painted, but have only one color left.
fn count_forced(deduction: &Deduction, painting: &Painting) -> usize {
    let both = deduction.colors.iter().zip(painting);
    both.filter(|(d, p)| d.is_some() && p.is_none()).count()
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
