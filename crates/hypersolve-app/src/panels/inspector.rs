//! The right panel's node settings, and the facts an Info node shows in the
//! middle.

use std::collections::HashMap;

use eframe::egui;
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::symmetry::Symmetry;
use hypersolve_core::{Notation, SignedPerm, Twist};

use crate::graph::model::{
    AxisMap, Eval, Kind, Node, Preview, Rewrite, SYMMETRY_PRESETS, Value, describe_symmetry,
    output_kind, rotation_notation,
};
use crate::panels::puzzle::SequenceEditor;
use crate::solver::{self, Phase, SolveMode, SolveSettings};
use crate::state::format_twists;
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

#[derive(Clone, Debug)]
enum Facts {
    State(StateFacts),
    Sequence(Analysis, Vec<Twist>),
    Symmetry(SignedPerm),
}

#[derive(Debug, Default)]
pub struct Inspector {
    /// Facts by output, with the value they are about (some take a while).
    cache: HashMap<OutPinId, (Value, Facts)>,
    /// The text box of the Sequence input being inspected.
    editor: (Option<NodeId>, SequenceEditor),
}

impl Inspector {
    /// The selected node's settings, and buttons to view or describe its outputs.
    /// Returns a View or Info node it added, to show.
    pub fn settings(
        &mut self,
        ui: &mut egui::Ui,
        snarl: &mut Snarl<Node>,
        node: Option<NodeId>,
    ) -> Option<NodeId> {
        let Some(node) = node.filter(|&n| snarl.get_node(n).is_some()) else {
            ui.weak("Select a node to see its settings.");
            return None;
        };
        ui.heading(snarl[node].title());
        ui.add_space(4.0);
        if self.editor.0 != Some(node) {
            self.editor = (Some(node), SequenceEditor::default());
        }
        // Whether a Transform's symmetry comes from a wire rather than its setting.
        let wired = |i: usize| {
            snarl[node].inputs().len() > i
                && !snarl.in_pin(InPinId { node, input: i }).remotes.is_empty()
        };
        let (view_on_wired, symmetry_wired) = (wired(0), wired(1));
        self.node_settings(ui, node, &mut snarl[node], view_on_wired, symmetry_wired);
        if snarl[node].outputs().is_empty() {
            return None;
        }
        ui.add_space(8.0);
        ui.separator();
        show_buttons(ui, snarl, node)
    }

    /// Everything known about an Info node's input, for the middle.
    pub fn facts(&mut self, ui: &mut egui::Ui, snarl: &Snarl<Node>, node: NodeId) {
        let Some(&remote) = snarl.in_pin(InPinId { node, input: 0 }).remotes.first() else {
            ui.weak("Connect a state, sequence or symmetry to this Info node.");
            return;
        };
        ui.heading(snarl[remote.node].title());
        match Eval::new(snarl).output(remote) {
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            Ok(v) => {
                let facts = match self.cache.get(&remote) {
                    Some((old, f)) if *old == v => f.clone(),
                    _ => {
                        let f = match &v {
                            Value::State(o) => Facts::State(StateFacts::of(o)),
                            Value::Sequence(s) => Facts::Sequence(tools::analyze(s), s.clone()),
                            Value::Symmetry(s) => Facts::Symmetry(*s),
                        };
                        self.cache.insert(remote, (v, f.clone()));
                        f
                    }
                };
                show(ui, &facts, remote);
            }
        }
    }

    /// The node's own settings (what isn't wired in).
    fn node_settings(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        node: &mut Node,
        view_on_wired: bool,
        symmetry_wired: bool,
    ) {
        match node {
            Node::SequenceInput { twists, preview } => {
                ui.label("Twists");
                self.editor
                    .1
                    .ui(ui, egui::Id::unique("sequence text").with(id), twists);
                if !view_on_wired {
                    ui.add_space(6.0);
                    preview_picker(ui, id, preview);
                }
            }
            Node::SymmetryInput { map } => {
                symmetry_editor(ui, id, map);
            }
            Node::Transform { symmetry } => {
                if symmetry_wired {
                    ui.weak("Symmetry from its input");
                } else {
                    symmetry_editor(ui, id, symmetry);
                }
            }
            Node::Simplify {
                rewrite,
                keep_rotation,
            } => {
                ui.radio_value(rewrite, Rewrite::Simplified, "Merge and cancel");
                ui.radio_value(rewrite, Rewrite::Canonical, "Solver moves only")
                    .on_hover_text("Rewrite each twist as a move of R, U, F or I, without merging");
                ui.checkbox(keep_rotation, "End with the rotation")
                    .on_hover_text(
                        "Append the whole-puzzle rotation, so the result matches exactly instead \
                     of up to rotation",
                    );
            }
            Node::View { preview } => {
                if !view_on_wired {
                    preview_picker(ui, id, preview);
                }
            }
            Node::Solve { settings, pick } => solve_settings(ui, id, settings, pick),
            Node::PaintInput { .. }
            | Node::Info
            | Node::SolvedState
            | Node::Apply
            | Node::Invert
            | Node::Combine => {}
        }
    }
}

/// A Solve node's settings, what its search has found, and Stop / Solve again.
fn solve_settings(ui: &mut egui::Ui, id: NodeId, settings: &mut SolveSettings, pick: &mut usize) {
    ui.horizontal(|ui| {
        ui.radio_value(&mut settings.mode, SolveMode::Fast, "Fast")
            .on_hover_text("Finds a short solution quickly, then keeps improving it");
        ui.radio_value(&mut settings.mode, SolveMode::Optimal, "Optimal")
            .on_hover_text("Finds the shortest solutions. This can take minutes.");
    });
    ui.horizontal(|ui| {
        let mut limited = settings.time_limit.is_some();
        if ui.checkbox(&mut limited, "Time limit").changed() {
            settings.time_limit = limited.then_some(2.0);
        }
        if let Some(t) = &mut settings.time_limit {
            ui.add(
                egui::DragValue::new(t)
                    .range(0.1..=3600.0)
                    .speed(0.1)
                    .suffix(" s"),
            );
        }
    });
    if settings.mode == SolveMode::Optimal {
        ui.horizontal(|ui| {
            ui.label("Solutions");
            ui.add(egui::DragValue::new(&mut settings.count).range(1..=100))
        });
    }

    ui.add_space(6.0);
    let Some(status) = solver::status(id) else {
        return;
    };
    let secs = status.elapsed().as_secs_f32();
    let line = match &status.phase {
        Phase::Loading => "Loading solver tables…".to_owned(),
        Phase::Running => format!("Searching… {secs:.1} s"),
        Phase::Done => format!("Done in {secs:.1} s"),
        Phase::Stopped => format!("Stopped after {secs:.1} s"),
        Phase::Failed(e) => e.clone(),
    };
    if matches!(status.phase, Phase::Failed(_)) {
        ui.colored_label(ui.visuals().error_fg_color, line);
    } else {
        ui.label(line);
    }
    if let Some(d) = status.lower {
        let exact = status.proven;
        ui.label(if exact {
            format!("Distance: exactly {d}")
        } else {
            format!("Distance: at least {d}")
        });
    }
    ui.horizontal(|ui| {
        if status.is_running() {
            if ui.button("Stop").clicked() {
                solver::stop(id);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        } else if ui.button("Solve again").clicked() {
            solver::restart(id);
        }
    });
    if status.solutions.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.label("Solutions (click to output one)");
    let shown = (*pick).min(status.solutions.len() - 1);
    for (i, s) in status.solutions.iter().enumerate() {
        let text = format!("{:>2} moves   {}", s.len(), crate::state::format_moves(s));
        let label =
            egui::Button::selectable(i == shown, egui::RichText::new(text).monospace()).truncate();
        if ui.add(label).clicked() {
            *pick = i;
        }
    }
}

/// What a view shows when no state is connected: solved colors or plain gray.
fn preview_picker(ui: &mut egui::Ui, id: NodeId, preview: &mut Preview) {
    ui.horizontal(|ui| {
        ui.label("Show on");
        egui::ComboBox::from_id_salt(("preview", id))
            .selected_text(match preview {
                Preview::Solved => "Solved",
                Preview::Gray => "Gray (no colors)",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(preview, Preview::Solved, "Solved");
                ui.selectable_value(preview, Preview::Gray, "Gray (no colors)");
            });
    });
}

/// "View" and "Info" buttons for `node`'s first output, adding a node wired to it.
fn show_buttons(ui: &mut egui::Ui, snarl: &mut Snarl<Node>, node: NodeId) -> Option<NodeId> {
    let from = OutPinId { node, output: 0 };
    let kind = output_kind(snarl, from);
    let mut added = None;
    ui.horizontal(|ui| {
        let viewable = matches!(kind, Some(Kind::State | Kind::Sequence));
        let view = ui
            .add_enabled(viewable, egui::Button::new("View"))
            .on_hover_text("Add a View node for this");
        let info = ui
            .add_enabled(kind.is_some(), egui::Button::new("Info"))
            .on_hover_text("Add an Info node for this");
        let (make, input) = if view.clicked() {
            (
                Node::View {
                    preview: Preview::Solved,
                },
                if kind == Some(Kind::State) { 0 } else { 1 },
            )
        } else if info.clicked() {
            (Node::Info, 0)
        } else {
            return;
        };
        let pos = snarl.get_node_info(node).expect("the node exists").pos + egui::vec2(260.0, 0.0);
        let new = snarl.insert_node(pos, make);
        snarl.connect(from, InPinId { node: new, input });
        added = Some(new);
    });
    added
}

const AXIS_NAMES: [&str; 4] = ["x (R)", "y (U)", "z (F)", "w (O)"];

/// A preset picker, and where each axis goes.
fn symmetry_editor(ui: &mut egui::Ui, node: NodeId, symmetry: &mut AxisMap) {
    let name = SYMMETRY_PRESETS
        .iter()
        .find(|(_, s)| s == symmetry)
        .map_or("Custom", |(n, _)| n);
    egui::ComboBox::from_id_salt(("symmetry", node))
        .selected_text(name)
        .width(220.0)
        .show_ui(ui, |ui| {
            for (n, s) in SYMMETRY_PRESETS {
                ui.selectable_value(symmetry, s, n);
            }
        });
    egui::Grid::new(("axes grid", node)).show(ui, |ui| {
        for i in 0..4 {
            ui.label(format!("{} →", AXIS_NAMES[i]));
            let negative = symmetry.neg >> i & 1 == 1;
            if ui
                .selectable_label(negative, if negative { "−" } else { "+" })
                .clicked()
            {
                symmetry.neg ^= 1 << i;
            }
            egui::ComboBox::from_id_salt(("axis", node, i))
                .selected_text(AXIS_NAMES[symmetry.perm[i] as usize])
                .width(70.0)
                .show_ui(ui, |ui| {
                    for (j, n) in AXIS_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut symmetry.perm[i], j as u8, *n);
                    }
                });
            ui.end_row();
        }
    });
    if symmetry.signed_perm().is_none() {
        ui.colored_label(ui.visuals().error_fg_color, "Two axes go to the same place");
    }
}

/// How many times `s` must be repeated to give the identity.
fn symmetry_order(s: SignedPerm) -> usize {
    let mut t = s;
    let mut k = 1;
    while t != SignedPerm::IDENTITY {
        t = t.compose(s);
        k += 1;
    }
    k
}

/// A row of facts: name, value, and a tooltip (empty for none).
type Fact = (&'static str, String, &'static str);

fn show(ui: &mut egui::Ui, facts: &Facts, pin: OutPinId) {
    // Titled groups of (name, value, tooltip) rows, shown in one grid.
    let mut sections: Vec<(&str, Vec<Fact>)> = Vec::new();
    let mut copy = None;
    let yes_no = |b: bool| if b { "Yes" } else { "No" }.to_owned();
    let order = |o: Option<u64>| o.map_or(format!("over {ORDER_LIMIT}"), |k| k.to_string());
    match facts {
        Facts::State(f) => {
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
        }
        Facts::Sequence(a, twists) => {
            let mut length = a.twists.to_string();
            if a.rotations > 0 {
                length += &format!(" ({} rotations)", a.rotations);
            }
            sections.push((
                "Sequence",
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
            copy = Some(twists);
        }
        Facts::Symmetry(s) => {
            let mut rows = vec![
                (
                    "Kind",
                    match (*s == SignedPerm::IDENTITY, s.is_rotation()) {
                        (true, _) => "Identity",
                        (false, true) => "Rotation",
                        (false, false) => "Reflection",
                    }
                    .to_owned(),
                    "",
                ),
                ("Order", symmetry_order(*s).to_string(), ""),
                ("Axes", describe_symmetry(*s), ""),
            ];
            if let Some(text) = rotation_notation(*s).filter(|t| !t.is_empty()) {
                rows.push(("As twists", text, ""));
            }
            sections.push(("Symmetry", rows));
        }
    }
    egui::Grid::new(pin)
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
    if let Some(twists) = copy {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(format_twists(twists));
            }
            if ui.button("Copy as MC4D").clicked() {
                ui.ctx().copy_text(Notation::Mc4d.format_sequence(twists));
            }
        });
    }
}
