//! How the graph's nodes look and connect, for `egui-snarl`.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Stroke, Ui};
use egui_snarl::ui::{PinInfo, SnarlViewer};
use egui_snarl::{InPin, NodeId, OutPin, OutPinId, Snarl};

use super::model::{Accepts, CATALOG, Category, Eval, Kind, Node, Output, depends_on, output_kind};

const STATE_COLOR: Color32 = Color32::from_rgb(0x4c, 0x9b, 0xe8);
const SEQUENCE_COLOR: Color32 = Color32::from_rgb(0xe8, 0xa3, 0x3c);
const SYMMETRY_COLOR: Color32 = Color32::from_rgb(0xb0, 0x6c, 0xe0);
const ANY_COLOR: Color32 = Color32::from_gray(0x90);

fn color(kind: Option<Kind>) -> Color32 {
    match kind {
        Some(Kind::State) => STATE_COLOR,
        Some(Kind::Sequence) => SEQUENCE_COLOR,
        Some(Kind::Symmetry) => SYMMETRY_COLOR,
        None => ANY_COLOR,
    }
}

/// How the graph is drawn: no collapse arrows, and zoom kept near 1 on first show so
/// text stays readable.
pub fn style() -> egui_snarl::ui::SnarlStyle {
    let mut style = egui_snarl::ui::SnarlStyle::new();
    style.collapsible = Some(false);
    // No blank space before the title (it is for dragging, but the whole header drags).
    style.header_drag_space = Some(egui::vec2(0.0, 16.0));
    style.min_scale = Some(0.3);
    style.max_scale = Some(1.25);
    style
}

/// Draws the graph, with every output evaluated beforehand.
pub struct Viewer {
    outputs: HashMap<OutPinId, Output>,
    /// The node in the main view, outlined.
    viewing: Option<NodeId>,
    highlight: Stroke,
    input_fill: Color32,
    display_fill: Color32,
}

impl Viewer {
    pub fn new(snarl: &Snarl<Node>, viewing: Option<NodeId>, visuals: &egui::Visuals) -> Viewer {
        let mut eval = Eval::new(snarl);
        let mut outputs = HashMap::new();
        for (node, n) in snarl.node_ids() {
            for output in 0..n.outputs().len() {
                let pin = OutPinId { node, output };
                outputs.insert(pin, eval.output(pin));
            }
        }
        Viewer {
            outputs,
            viewing,
            highlight: Stroke::new(2.0, visuals.selection.stroke.color),
            input_fill: visuals.selection.bg_fill.gamma_multiply(0.35),
            display_fill: Color32::from_rgb(60, 150, 90).gamma_multiply(0.35),
        }
    }
}

impl SnarlViewer<Node> for Viewer {
    fn title(&mut self, node: &Node) -> String {
        node.title().to_owned()
    }

    fn node_frame(
        &mut self,
        default: egui::Frame,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        _snarl: &Snarl<Node>,
    ) -> egui::Frame {
        if Some(node) == self.viewing {
            default.stroke(self.highlight)
        } else {
            default
        }
    }

    fn header_frame(
        &mut self,
        default: egui::Frame,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        snarl: &Snarl<Node>,
    ) -> egui::Frame {
        // Inputs and displays get tinted headers, so the ends of the graph stand out.
        match snarl[node].category() {
            Category::Input => default.fill(self.input_fill),
            Category::Display => default.fill(self.display_fill),
            Category::Operation => default,
        }
    }

    fn inputs(&mut self, node: &Node) -> usize {
        node.inputs().len()
    }

    fn outputs(&mut self, node: &Node) -> usize {
        node.outputs().len()
    }

    fn show_input(
        &mut self,
        pin: &InPin,
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) -> impl egui_snarl::ui::SnarlPin + 'static {
        let n = &snarl[pin.id.node];
        let (_, accepts) = n.inputs()[pin.id.input];
        let kind = match accepts {
            Accepts::Kind(k) => Some(k),
            Accepts::Any => pin.remotes.first().and_then(|r| output_kind(snarl, *r)),
        };
        // Pins are told apart by color; only ambiguous ones are named.
        if let Some(label) = n.input_label(pin.id.input) {
            ui.weak(label);
        }
        PinInfo::circle().with_fill(color(kind))
    }

    fn show_output(
        &mut self,
        pin: &OutPin,
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) -> impl egui_snarl::ui::SnarlPin + 'static {
        let searching = matches!(snarl[pin.id.node], Node::Solve { .. })
            && crate::solver::status(pin.id.node).is_some_and(|s| s.is_running());
        match self.outputs.get(&pin.id) {
            Some(Err(e)) if searching => {
                ui.add(egui::Spinner::new().size(12.0)).on_hover_text(e);
            }
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, "⚠")
                    .on_hover_text(e);
            }
            _ => {}
        }
        PinInfo::circle().with_fill(color(output_kind(snarl, pin.id)))
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<Node>) {
        let (_, accepts) = snarl[to.id.node].inputs()[to.id.input];
        if let (Accepts::Kind(k), Some(got)) = (accepts, output_kind(snarl, from.id))
            && k != got
        {
            return;
        }
        if depends_on(snarl, from.id.node, to.id.node) {
            return;
        }
        for &remote in &to.remotes {
            snarl.disconnect(remote, to.id);
        }
        snarl.connect(from.id, to.id);
    }

    fn has_graph_menu(&mut self, _pos: egui::Pos2, _snarl: &mut Snarl<Node>) -> bool {
        true
    }

    fn show_graph_menu(&mut self, pos: egui::Pos2, ui: &mut Ui, snarl: &mut Snarl<Node>) {
        ui.label("Add a node");
        for (name, help, make) in CATALOG {
            let mut button = ui.button(*name);
            if !help.is_empty() {
                button = button.on_hover_text(*help);
            }
            if button.clicked() {
                snarl.insert_node(pos, make());
                ui.close();
            }
        }
    }

    fn has_node_menu(&mut self, _node: &Node) -> bool {
        true
    }

    fn show_node_menu(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) {
        if ui.button("Duplicate").clicked() {
            let info = snarl.get_node_info(node).expect("the node exists");
            let (pos, copy) = (info.pos + egui::vec2(30.0, 30.0), info.value.clone());
            snarl.insert_node(pos, copy);
            ui.close();
        }
        if ui.button("Remove").clicked() {
            snarl.remove_node(node);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
    use egui_snarl::ui::{SnarlStyle, SnarlWidget, get_selected_nodes};
    use std::collections::HashSet;

    /// Clicks with the real egui input path, as the app gets it: a plain click on
    /// a node must select it (and only it), so the app can view it.
    #[test]
    fn a_plain_click_selects_a_node() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("click test graph");
        let mut snarl = Snarl::new();
        let a = snarl.insert_node(pos2(60.0, 60.0), Node::Apply);
        let b = snarl.insert_node(pos2(360.0, 60.0), Node::Invert);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0));
        let frame = |events: Vec<Event>, snarl: &mut Snarl<Node>| {
            let input = RawInput {
                screen_rect: Some(screen),
                events,
                ..RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let mut viewer = Viewer::new(snarl, None, ui.visuals());
                SnarlWidget::new()
                    .id(id)
                    .style(SnarlStyle::new())
                    .show(snarl, &mut viewer, ui);
            });
            out.textures_delta.clear();
        };
        for _ in 0..3 {
            frame(Vec::new(), &mut snarl);
        }
        let mut selected_by_some_click = HashSet::new();
        for y in (0..400).step_by(15) {
            for x in (0..800).step_by(15) {
                let pos = pos2(x as f32, y as f32);
                let button = |pressed| Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                frame(vec![Event::PointerMoved(pos)], &mut snarl);
                frame(vec![button(true)], &mut snarl);
                frame(vec![button(false)], &mut snarl);
                let selected = get_selected_nodes(id, &ctx);
                assert!(selected.len() <= 1, "{selected:?}");
                selected_by_some_click.extend(selected);
            }
        }
        assert!(
            selected_by_some_click.contains(&a),
            "{selected_by_some_click:?}"
        );
        assert!(
            selected_by_some_click.contains(&b),
            "{selected_by_some_click:?}"
        );
    }
}
