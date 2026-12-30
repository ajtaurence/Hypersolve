//! The two ends of the problem, side by side: each a start and the twists after it.

use eframe::egui::{self, Stroke, vec2};
use hypersolve_core::Notation;

use crate::panels::puzzle::SequenceEditor;
use crate::problem::{Base, Endpoint, Problem};
use crate::state::format_twists;
use crate::tools;

/// One of the problem's ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    From,
    To,
}

impl End {
    pub fn name(self) -> &'static str {
        match self {
            End::From => "From",
            End::To => "To",
        }
    }

    pub fn of(self, p: &Problem) -> &Endpoint {
        match self {
            End::From => &p.from,
            End::To => &p.to,
        }
    }

    pub fn of_mut(self, p: &mut Problem) -> &mut Endpoint {
        match self {
            End::From => &mut p.from,
            End::To => &mut p.to,
        }
    }
}

/// What the user asked for, beyond edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Show this end's puzzle, to edit it.
    Show(End),
    Swap,
    /// Look for shorter twists that do the same.
    Shorten(End),
    Details(End),
}

#[derive(Debug, Default)]
pub struct Ends {
    editors: [SequenceEditor; 2],
}

const MIRRORS: [&str; 4] = ["R ↔ L", "U ↔ D", "F ↔ B", "O ↔ I"];

impl Ends {
    /// An end whose text can't be read as twists, if there is one.
    pub fn unreadable(&self) -> Option<End> {
        [End::From, End::To]
            .into_iter()
            .find(|&e| self.editors[e as usize].is_unreadable())
    }

    /// Both ends, `shown` being the one in the view.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        problem: &mut Problem,
        shown: Option<End>,
    ) -> Option<Action> {
        let mut action = None;
        let swap = 34.0;
        let gap = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - swap) / 2.0 - gap).max(200.0);
        ui.horizontal_top(|ui| {
            for end in [End::From, End::To] {
                let on = shown == Some(end);
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    let v = ui.visuals();
                    let stroke = if on {
                        Stroke::new(1.5, v.selection.stroke.color)
                    } else {
                        v.widgets.noninteractive.bg_stroke
                    };
                    egui::Frame::group(ui.style())
                        .stroke(stroke)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical(|ui| {
                                action = action.or(self.end(ui, end, end.of_mut(problem), on));
                            });
                        });
                });
                if end == End::From
                    && ui
                        .add(egui::Button::new("⇄").min_size(vec2(swap - gap, 24.0)))
                        .on_hover_text("Swap")
                        .clicked()
                {
                    action = Some(Action::Swap);
                }
            }
        });
        if action == Some(Action::Swap) {
            // Text that isn't read yet goes along.
            self.editors.swap(0, 1);
        }
        action
    }

    fn end(
        &mut self,
        ui: &mut egui::Ui,
        end: End,
        e: &mut Endpoint,
        shown: bool,
    ) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            let title = egui::RichText::new(end.name()).strong();
            if ui.selectable_label(shown, title).clicked() {
                action = Some(Action::Show(end));
            }
            for base in Base::ALL {
                let r = ui.radio(e.base == base, base.name());
                // Random draws again when it is already chosen.
                if r.clicked() {
                    e.set_base(base);
                    action = Some(Action::Show(end));
                }
                if base == Base::Random {
                    r.on_hover_text("Click again for another");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Edit ⏷", |ui| {
                    action = action.or(edit_menu(ui, end, e));
                });
                // It replaces both ends, so neither may be half done.
                let ready = self.unreadable().is_none() && e.start().is_ok();
                if ui
                    .add_enabled(ready && !e.twists.is_empty(), egui::Button::new("Shorten"))
                    .on_hover_text("Find fewer twists that do the same")
                    .clicked()
                {
                    action = Some(Action::Shorten(end));
                }
            });
        });
        let id = egui::Id::unique("twists").with(end.name());
        if self.editors[end as usize].ui(ui, id, &mut e.twists) && !shown {
            action = action.or(Some(Action::Show(end)));
        }
        action
    }
}

/// Tools for an end's twists.
fn edit_menu(ui: &mut egui::Ui, end: End, e: &mut Endpoint) -> Option<Action> {
    let any = !e.twists.is_empty();
    let item =
        |ui: &mut egui::Ui, name: &str| ui.add_enabled(any, egui::Button::new(name)).clicked();
    if item(ui, "Invert") {
        e.twists = tools::invert(&e.twists);
    }
    ui.add_enabled_ui(any, |ui| {
        ui.menu_button("Mirror", |ui| {
            for (axis, name) in MIRRORS.iter().enumerate() {
                if ui.button(*name).clicked() {
                    e.twists = tools::mirror(&e.twists, axis);
                }
            }
        });
    });
    if item(ui, "Merge and cancel") {
        e.twists = tools::merge(&e.twists);
    }
    if item(ui, "Clear") {
        e.twists.clear();
    }
    ui.separator();
    if item(ui, "Copy") {
        ui.ctx().copy_text(format_twists(&e.twists));
    }
    if item(ui, "Copy as MC4D") {
        ui.ctx()
            .copy_text(Notation::Mc4d.format_sequence(&e.twists));
    }
    ui.separator();
    ui.button("Details")
        .clicked()
        .then_some(Action::Details(end))
}
