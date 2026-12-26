//! The window: the selected node's view in the middle, the inspector on the right,
//! and the node graph along the bottom.

use eframe::egui;
use egui_snarl::ui::{SnarlWidget, get_selected_nodes};
use egui_snarl::{NodeId, Snarl};
use serde::{Deserialize, Serialize};

use crate::graph::model::Node;
use crate::graph::viewer::Viewer;
use crate::graph::{self, Scene};
use crate::panels::paint::{PaintPanel, ViewParts};
use crate::panels::{inspector::Inspector, timeline::Timeline};
use crate::render::geometry::{Camera, Projection, Style};
use crate::render::widget::{Controls, PuzzleView, ViewSettings};
use crate::state::Session;

/// Settings kept between runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub camera: Camera,
    pub projection: Projection,
    pub style: Style,
    pub controls: Controls,
}

const GRAPH_KEY: &str = "graph";

fn graph_id() -> egui::Id {
    egui::Id::unique("hypersolve graph")
}

pub struct App {
    settings: Settings,
    graph: Snarl<Node>,
    /// The node shown in the main view (an input being edited, a View or an Info),
    /// and its view's session.
    viewing: Option<NodeId>,
    /// The node whose settings are on the right, and the graph's selection last
    /// frame (the view and settings change only when it does).
    selected: Option<NodeId>,
    last_selection: Option<NodeId>,
    session: Session,
    /// A viewed Sequence input's twists as last copied between it and the session,
    /// to tell which side changed.
    synced: Vec<hypersolve_core::Twist>,
    timeline: Timeline,
    view: PuzzleView,
    inspector: Inspector,
    paint: PaintPanel,
    help: bool,
    settings_open: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        crate::solver::set_context(&cc.egui_ctx);
        // Arrows (←, →) aren't in the default proportional font: fall back to Hack.
        let mut fonts = egui::FontDefinitions::default();
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            family.push("Hack".to_owned());
        }
        cc.egui_ctx.set_fonts(fonts);
        let storage = cc.storage;
        App {
            settings: storage
                .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
                .unwrap_or_default(),
            graph: storage
                .and_then(|s| eframe::get_value(s, GRAPH_KEY))
                .unwrap_or_else(graph::starter),
            viewing: None,
            selected: None,
            last_selection: None,
            session: Session::default(),
            synced: Vec::new(),
            timeline: Timeline::default(),
            view: PuzzleView::default(),
            inspector: Inspector::default(),
            paint: PaintPanel::default(),
            help: false,
            settings_open: false,
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Hypersolve");
            ui.separator();
            if ui
                .selectable_label(self.settings_open, "⚙ Settings")
                .clicked()
            {
                self.settings_open = !self.settings_open;
            }
            if ui
                .selectable_label(self.help, "❓ Help")
                .on_hover_text("F1")
                .clicked()
            {
                self.help = !self.help;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let puzzle = matches!(self.scene(), Some(Ok(_)));
                if let Some(n) = self.viewing.and_then(|n| self.graph.get_node(n)) {
                    if puzzle && self.session.is_solved() {
                        ui.colored_label(egui::Color32::from_rgb(80, 200, 120), "Solved");
                        ui.separator();
                    }
                    ui.label(format!("Viewing: {}", n.title()));
                }
            });
        });
    }

    /// Shows `node` in the main view, with a fresh session.
    fn view_node(&mut self, node: NodeId) {
        if Some(node) == self.viewing {
            return;
        }
        self.viewing = Some(node);
        self.session = Session::default();
        self.timeline = Timeline::default();
        if let Some(Ok(scene)) = self.scene() {
            self.session = Session::starting_at(scene.start, scene.start_label);
            self.session.set_timeline(&scene.twists);
            self.session.take_animation();
            self.synced = scene.twists;
        }
    }

    /// Brings the view's session in line with the viewed node, which may have
    /// changed (or gone) since last frame.
    fn sync_view(&mut self) {
        if self
            .viewing
            .is_some_and(|n| self.graph.get_node(n).is_none())
        {
            self.viewing = None;
        }
        if self
            .selected
            .is_some_and(|n| self.graph.get_node(n).is_none())
        {
            self.selected = None;
        }
        if let Some(Ok(scene)) = self.scene() {
            self.session.set_start(scene.start, &scene.start_label);
            if !scene.editable {
                // Keep the timeline's position unless the sequence changed.
                self.session.set_timeline(&scene.twists);
            } else if scene.twists != self.synced {
                // Typed into the node: an edit that can be undone.
                self.session.edit_to(&scene.twists);
                self.synced = scene.twists;
            }
        }
    }

    /// Whether the viewed node's twists can be edited in the view.
    fn editable(&self) -> bool {
        matches!(
            self.viewing.and_then(|n| self.graph.get_node(n)),
            Some(Node::SequenceInput { .. })
        )
    }

    /// Whether the viewed node is painted rather than twisted.
    fn painting(&self) -> bool {
        matches!(
            self.viewing.and_then(|n| self.graph.get_node(n)),
            Some(Node::PaintInput { .. })
        )
    }

    /// The puzzle scene of the viewed node, if it shows a puzzle.
    fn scene(&self) -> Option<Result<Scene, String>> {
        self.viewing
            .filter(|&n| {
                matches!(
                    self.graph.get_node(n),
                    Some(Node::SequenceInput { .. } | Node::View { .. })
                )
            })
            .map(|n| graph::scene(&self.graph, n))
    }

    /// The viewed node, if it is an Info node.
    fn info(&self) -> Option<NodeId> {
        self.viewing
            .filter(|&n| matches!(self.graph.get_node(n), Some(Node::Info)))
    }

    /// Writes a Sequence input's edits (from the view, timeline or keys) back into
    /// the node.
    fn write_back(&mut self) {
        let Some(n) = self.viewing else { return };
        if let Some(Node::SequenceInput { twists, .. }) = self.graph.get_node_mut(n)
            && self.session.timeline() != self.synced
        {
            self.synced = self.session.timeline().to_vec();
            *twists = self.synced.clone();
        }
    }

    fn shortcuts(&mut self, ui: &egui::Ui) {
        use egui::{Key, Modifiers as M};
        if ui.input_mut(|i| i.consume_key(M::NONE, Key::F1)) {
            self.help = !self.help;
        }
        if ui.ctx().egui_wants_keyboard_input() || !matches!(self.scene(), Some(Ok(_))) {
            return;
        }
        let editable = self.editable();
        let s = &mut self.session;
        let t = &mut self.timeline;
        ui.input_mut(|i| {
            let forward = i.consume_key(M::NONE, Key::ArrowRight);
            let back = i.consume_key(M::NONE, Key::ArrowLeft);
            if forward || back {
                t.playing = false;
            }
            if back {
                s.step_back();
            }
            if forward {
                s.step_forward();
            }
            if editable {
                let redo = i.consume_key(M::COMMAND | M::SHIFT, Key::Z)
                    || i.consume_key(M::COMMAND, Key::Y);
                let undo = i.consume_key(M::COMMAND, Key::Z);
                let backspace = i.consume_key(M::NONE, Key::Backspace);
                let delete = i.consume_key(M::NONE, Key::Delete);
                if undo || redo || backspace || delete {
                    t.playing = false;
                }
                if undo {
                    s.undo();
                }
                if redo {
                    s.redo();
                }
                if (backspace || delete) && !t.delete_selection(s) {
                    if backspace {
                        s.delete_before();
                    } else {
                        s.delete_after();
                    }
                }
            }
            if i.consume_key(M::NONE, Key::Home) {
                t.playing = false;
                s.jump(0);
            }
            if i.consume_key(M::NONE, Key::End) {
                t.playing = false;
                s.jump(s.timeline().len());
            }
            if i.consume_key(M::NONE, Key::Space) {
                t.toggle_play(s);
            }
        });
        let copy = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        if copy && let Some(text) = t.selection_text(s) {
            ui.ctx().copy_text(text);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(ui);

        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("graph")
            .resizable(true)
            .default_size(340.0)
            .min_size(120.0)
            .show(ui, |ui| {
                let mut viewer = Viewer::new(&self.graph, self.viewing, ui.visuals());
                SnarlWidget::new()
                    .id(graph_id())
                    .style(crate::graph::viewer::style())
                    .show(&mut self.graph, &mut viewer, ui);
            });
        // A newly selected node gets the settings panel, and the view if it has one.
        let selection = get_selected_nodes(graph_id(), &ctx).last().copied();
        if selection != self.last_selection {
            self.last_selection = selection;
            self.selected = selection;
            if let Some(n) = selection
                && graph::has_view(&self.graph[n])
            {
                self.view_node(n);
            }
        }
        self.sync_view();
        // Searches of removed Solve nodes stop.
        let graph = &self.graph;
        crate::solver::retain(|n| matches!(graph.get_node(n), Some(Node::Solve { .. })));
        let mut added = None;
        egui::Panel::right("settings")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    added = self.inspector.settings(ui, &mut self.graph, self.selected);
                });
            });
        if let Some(n) = added {
            self.view_node(n);
        }

        if self.painting() {
            let node = self.viewing.and_then(|n| self.graph.get_node_mut(n));
            if let Some(Node::PaintInput {
                painting,
                live_fill,
            }) = node
            {
                let s = &mut self.settings;
                egui::CentralPanel::default().show(ui, |ui| {
                    self.paint.ui(
                        ui,
                        painting,
                        live_fill,
                        ViewParts {
                            camera: &mut s.camera,
                            projection: &s.projection,
                            style: &s.style,
                            controls: &s.controls,
                        },
                    );
                });
            }
            self.windows(&ctx);
            return;
        }
        if let Some(info) = self.info() {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.inspector.facts(ui, &self.graph, info);
                });
            });
            self.windows(&ctx);
            return;
        }

        let scene = self.scene();
        let editable = matches!(&scene, Some(Ok(s)) if s.editable);
        let gray = matches!(&scene, Some(Ok(s)) if s.gray);
        self.timeline.editable = editable;
        // A timeline only when there are twists to play or edit.
        if matches!(&scene, Some(Ok(s)) if s.editable || !s.twists.is_empty()) {
            egui::Panel::bottom("timeline")
                .resizable(false)
                .show(ui, |ui| self.timeline.ui(ui, &mut self.session));
        }
        egui::CentralPanel::default().show(ui, |ui| match &scene {
            None => {
                ui.centered_and_justified(|ui| {
                    ui.weak(
                        "Click a Sequence input, Paint input, View or Info node in the graph \
                         below to see it here.",
                    );
                });
            }
            Some(Err(e)) => {
                ui.centered_and_justified(|ui| {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                });
            }
            Some(Ok(_)) => {
                let s = &mut self.settings;
                let view = ViewSettings {
                    camera: &mut s.camera,
                    projection: &s.projection,
                    style: &s.style,
                    controls: &s.controls,
                    editable,
                    gray,
                };
                self.view.ui(ui, &mut self.session, view);
            }
        });
        self.timeline
            .tick(&ctx, &mut self.session, self.view.is_idle());
        self.write_back();
        self.windows(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
        eframe::set_value(storage, GRAPH_KEY, &self.graph);
    }
}

/// Helpers for `screens.rs`, standing in for clicks.
#[cfg(test)]
impl App {
    /// Selects (and views, if it has a view) the first node titled `title`.
    pub fn show_node(&mut self, title: &str) {
        let (n, node) = self
            .graph
            .node_ids()
            .find(|(_, n)| n.title() == title)
            .expect("a node with that title");
        let viewable = graph::has_view(node);
        self.selected = Some(n);
        if viewable {
            self.view_node(n);
        }
    }

    /// Adds a node from the catalog below the others, and shows it.
    pub fn add_and_show(&mut self, catalog: &[crate::graph::model::CatalogEntry], title: &str) {
        let (_, _, make) = catalog
            .iter()
            .find(|(t, _, _)| *t == title)
            .expect("in the catalog");
        let n = self.graph.insert_node(egui::pos2(0.0, 230.0), make());
        self.selected = Some(n);
        if graph::has_view(&self.graph[n]) {
            self.view_node(n);
        }
    }

    pub fn open_windows(&mut self) {
        self.help = true;
        self.settings_open = true;
    }
}

impl App {
    /// The Settings and Help windows.
    fn windows(&mut self, ctx: &egui::Context) {
        egui::Window::new("Settings")
            .collapsible(false)
            .open(&mut self.settings_open)
            .default_width(380.0)
            .vscroll(true)
            .show(ctx, |ui| {
                crate::panels::settings::ui(ui, &mut self.settings)
            });
        crate::panels::help::window(ctx, &mut self.help);
    }
}
