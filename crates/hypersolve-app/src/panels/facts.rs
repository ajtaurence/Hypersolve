//! The Details window: everything known about one end of the problem.

use eframe::egui;
use hypersolve_core::Twist;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::symmetry::Symmetry;

use crate::problem::Endpoint;
use crate::tools::{self, Analysis, ORDER_LIMIT};

/// Facts about a state.
#[derive(Clone, Debug)]
struct StateFacts {
    exactly_solved: bool,
    solved: bool,
    index: u128,
    odd: bool,
    order: Option<u64>,
    /// How many of the 384 symmetries leave it unchanged (up to rotation).
    symmetries: usize,
    /// Distinct states in its class (symmetric images and their inverses; of 768).
    class_size: usize,
    /// Whether its inverse is in its class (a symmetric image of it).
    inverse_in_class: bool,
    /// Its class's representative's index.
    representative: u128,
}

impl StateFacts {
    fn of(o: &Oracle) -> StateFacts {
        let cube = o.to_cube();
        StateFacts {
            exactly_solved: *o == Oracle::SOLVED,
            solved: o.is_solved(),
            index: cube.index(),
            odd: cube.permutation_parity(),
            order: tools::order(o),
            symmetries: Symmetry::all()
                .filter(|&s| cube.conjugate(s).0 == cube)
                .count(),
            class_size: cube.orbit_size(),
            inverse_in_class: {
                let inv = cube.inverse();
                Symmetry::all().any(|s| inv.conjugate(s).0 == cube)
            },
            representative: cube.canonical().index(),
        }
    }
}

/// Facts by what they are about (some take a while to work out).
#[derive(Debug, Default)]
pub struct Details {
    cache: Option<(Oracle, Vec<Twist>, StateFacts, Analysis)>,
}

/// A row of facts: name, value, and a tooltip (empty for none).
type Fact = (&'static str, String, &'static str);

impl Details {
    pub fn ui(&mut self, ui: &mut egui::Ui, end: &Endpoint) {
        if end.open_start().is_some() {
            ui.label("Partly painted, so it isn't one state.");
            return;
        }
        let state = match end.state() {
            Ok(o) => o,
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return;
            }
        };
        let current = matches!(&self.cache, Some((o, t, ..)) if *o == state && *t == end.twists);
        if !current {
            self.cache = Some((
                state,
                end.twists.clone(),
                StateFacts::of(&state),
                tools::analyze(&end.twists),
            ));
        }
        if let Some((_, twists, f, a)) = &self.cache {
            show(ui, f, (!twists.is_empty()).then_some(a));
        }
    }
}

fn show(ui: &mut egui::Ui, f: &StateFacts, twists: Option<&Analysis>) {
    // Titled groups of (name, value, tooltip) rows, shown in one grid.
    let mut sections: Vec<(&str, Vec<Fact>)> = Vec::new();
    let yes_no = |b: bool| if b { "Yes" } else { "No" }.to_owned();
    let order = |o: Option<u64>| o.map_or(format!("over {ORDER_LIMIT}"), |k| k.to_string());
    if let Some(a) = twists {
        let mut length = a.twists.to_string();
        if a.rotations > 0 {
            length += &format!(" ({} rotations)", a.rotations);
        }
        sections.push((
            "Twists",
            vec![
                ("Twists", length, ""),
                (
                    "Solver moves",
                    a.moves.to_string(),
                    "Length in the solver's metric (STM), after merging",
                ),
                (
                    "Rotation left",
                    if a.rotation.is_empty() {
                        "None".to_owned()
                    } else {
                        a.rotation.clone()
                    },
                    "",
                ),
                ("Order", order(a.order), "Repetitions that return to solved"),
            ],
        ));
    }
    sections.push((
        "State",
        vec![
            (
                "Solved",
                match (f.exactly_solved, f.solved) {
                    (true, _) => "Yes".to_owned(),
                    (false, true) => "Yes, but rotated".to_owned(),
                    _ => "No".to_owned(),
                },
                "",
            ),
            (
                "Index",
                f.index.to_string(),
                "Unique number for the state, ignoring how the whole puzzle is turned",
            ),
            (
                "Parity",
                if f.odd { "Odd" } else { "Even" }.to_owned(),
                "Of the piece permutation",
            ),
            (
                "Order",
                order(f.order),
                "Repetitions of a sequence reaching it that return to solved",
            ),
        ],
    ));
    sections.push((
        "Symmetry",
        vec![
            (
                "Symmetries",
                format!("{} of 384", f.symmetries),
                "Rotations and reflections of 4D space that leave it unchanged",
            ),
            (
                "Class size",
                format!("{} of 768", f.class_size),
                "Its symmetric images and their inverses, which all have the same \
                         distance",
            ),
            ("Inverse in class", yes_no(f.inverse_in_class), ""),
            (
                "Representative",
                f.representative.to_string(),
                "Index of the state that stands for the class",
            ),
        ],
    ));
    egui::Grid::new("details")
        .num_columns(2)
        .spacing([24.0, 6.0])
        .show(ui, |ui| {
            for (i, (title, rows)) in sections.into_iter().enumerate() {
                if i > 0 {
                    // A blank row between groups.
                    ui.label("");
                    ui.end_row();
                }
                ui.strong(title);
                ui.end_row();
                for (name, value, tip) in rows {
                    let label = ui.weak(name);
                    if !tip.is_empty() {
                        label.on_hover_text(tip);
                    }
                    // Long numbers in monospace, so their digits line up.
                    if value.len() > 12 && value.bytes().all(|b| b.is_ascii_digit()) {
                        ui.monospace(value);
                    } else {
                        ui.label(value);
                    }
                    ui.end_row();
                }
            }
        });
}
