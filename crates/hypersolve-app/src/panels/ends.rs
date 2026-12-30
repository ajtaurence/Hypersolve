//! The two ends of the problem, side by side: each a start and the twists after it.

use eframe::egui::{self, Stroke, vec2};
use hypersolve::scramble::Seed;
use hypersolve_core::{Notation, Twist};

use crate::panels::text::TextEditor;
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
    /// Look for twists that lead here from solved.
    Reach(End),
    Details(End),
}

#[derive(Debug, Default)]
pub struct Ends {
    twists: [TextEditor<Vec<Twist>>; 2],
    seeds: [TextEditor<Seed>; 2],
    /// Whether the boxes have been swapped, an odd number of times. Their ids stay with
    /// them, since egui keeps what can be undone in a box by its id.
    swapped: bool,
}

const MIRRORS: [&str; 4] = ["R ↔ L", "U ↔ D", "F ↔ B", "O ↔ I"];

impl Ends {
    /// What can't be read of what is typed at either end, if anything.
    pub fn unreadable(&self, problem: &Problem) -> Option<String> {
        [End::From, End::To].into_iter().find_map(|end| {
            // The box may have gone since it was last drawn.
            let random = end.of(problem).base == Base::Random;
            let what = if self.twists[end as usize].is_unreadable() {
                "twists"
            } else if random && self.seeds[end as usize].is_unreadable() {
                "seed"
            } else {
                return None;
            };
            Some(format!("{}: the {what} can't be read", end.name()))
        })
    }

    /// Both ends, `shown` being the one in the view.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        problem: &mut Problem,
        shown: Option<End>,
    ) -> Option<Action> {
        let mut action = None;
        // Shortening and the like replace both ends, so neither may be half done.
        let ready = self.unreadable(problem).is_none();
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
                                action =
                                    action.or(self.end(ui, end, end.of_mut(problem), on, ready));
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
            self.twists.swap(0, 1);
            self.seeds.swap(0, 1);
            self.swapped ^= true;
        }
        action
    }

    fn end(
        &mut self,
        ui: &mut egui::Ui,
        end: End,
        e: &mut Endpoint,
        shown: bool,
        ready: bool,
    ) -> Option<Action> {
        // An open painting can be reached, but nothing else can be done from it.
        let reachable = ready && e.shown_start().is_ok();
        let ready = ready && e.start().is_ok();
        let mut action = None;
        ui.horizontal(|ui| {
            let title = egui::RichText::new(end.name()).strong();
            if ui.selectable_label(shown, title).clicked() {
                action = Some(Action::Show(end));
            }
            for base in Base::ALL {
                let r = ui.radio(e.base == base, base.name());
                if r.clicked() {
                    e.base = base;
                    action = Some(Action::Show(end));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Edit ⏷", |ui| {
                    action = action.or(edit_menu(ui, end, e, reachable));
                });
                if ui
                    .add_enabled(ready && !e.twists.is_empty(), egui::Button::new("Shorten"))
                    .on_hover_text("Find fewer twists that do the same")
                    .clicked()
                {
                    action = Some(Action::Shorten(end));
                }
            });
        });
        let mut typing = false;
        let which = (end == End::To) ^ self.swapped;
        if e.base != Base::Random {
            // What can't be read is forgotten rather than kept out of sight.
            self.seeds[end as usize] = TextEditor::default();
        } else {
            let id = egui::Id::unique("seed").with(which);
            let editor = &mut self.seeds[end as usize];
            ui.horizontal(|ui| {
                let help = "The random state is worked out from this, so anyone with the same \
                            seed gets the same state.";
                ui.label("Seed").on_hover_text(help);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("New").clicked() {
                        e.draw_seed();
                        action = action.or(Some(Action::Show(end)));
                    }
                    let read = !editor.is_unreadable();
                    if ui.add_enabled(read, egui::Button::new("Copy")).clicked() {
                        ui.ctx().copy_text(e.seed.to_string());
                    }
                    let width = ui.available_width();
                    typing |= editor.ui(ui, id, "Hex digits", width, &mut e.seed);
                });
            });
            editor.error(ui);
        }
        let id = egui::Id::unique("twists").with(which);
        let hint = "Type or paste twists, e.g. RU IF2 xw";
        let editor = &mut self.twists[end as usize];
        typing |= editor.ui(ui, id, hint, f32::INFINITY, &mut e.twists);
        editor.error(ui);
        if typing && !shown {
            action = action.or(Some(Action::Show(end)));
        }
        action
    }
}

/// Tools for an end's twists.
fn edit_menu(ui: &mut egui::Ui, end: End, e: &mut Endpoint, reachable: bool) -> Option<Action> {
    let mut action = None;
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
    if ui
        .add_enabled(reachable, egui::Button::new("Find twists from solved"))
        .on_hover_text("Twists that bring a solved puzzle to this state, such as a scramble")
        .clicked()
    {
        action = Some(Action::Reach(end));
    }
    let done = e.base == Base::Painted && e.twists.is_empty();
    if ui
        .add_enabled(
            reachable && !done,
            egui::Button::new("Make into a painting"),
        )
        .on_hover_text("Paint what it looks like, to erase what doesn't matter")
        .clicked()
    {
        e.make_painting();
        action = Some(Action::Show(end));
    }
    if ui.button("Details").clicked() {
        action = Some(Action::Details(end));
    }
    action
}
