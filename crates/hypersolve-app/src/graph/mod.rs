//! The node graph: states and sequences built from nodes, and what the main view
//! shows for the selected node. See `docs/design/app.md`.

pub mod model;
pub mod viewer;

use eframe::egui::pos2;
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use hypersolve_core::Twist;
use hypersolve_core::oracle::Oracle;

use model::{Eval, Node, Preview, Value};

/// What the main view shows for a node: a start state and twists played from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub start: Oracle,
    pub start_label: String,
    pub twists: Vec<Twist>,
    /// For a Sequence input: the view edits the node's twists.
    pub editable: bool,
    /// Drawn without colors.
    pub gray: bool,
}

/// What input `i` of `node` is called as a start: its source node's title, or
/// `default` when nothing is connected.
fn source_label(snarl: &Snarl<Node>, node: NodeId, i: usize, default: &str) -> String {
    match snarl.in_pin(InPinId { node, input: i }).remotes.first() {
        Some(r) => snarl[r.node].title().to_owned(),
        None => default.to_owned(),
    }
}

/// Whether input `i` of `node` is connected.
fn connected(snarl: &Snarl<Node>, node: NodeId, i: usize) -> bool {
    !snarl.in_pin(InPinId { node, input: i }).remotes.is_empty()
}

/// Whether selecting `node` shows something in the middle (rather than only its
/// settings).
pub fn has_view(node: &Node) -> bool {
    matches!(
        node,
        Node::SequenceInput { .. } | Node::PaintInput { .. } | Node::View { .. } | Node::Info
    )
}

/// The puzzle scene for a Sequence input or View node, or why it has none.
pub fn scene(snarl: &Snarl<Node>, node: NodeId) -> Result<Scene, String> {
    let mut eval = Eval::new(snarl);
    let state = |v: Value| match v {
        Value::State(o) => Ok(o),
        _ => Err("expected a state".to_owned()),
    };
    let sequence = |v: Value| match v {
        Value::Sequence(s) => Ok(s),
        _ => Err("expected a sequence".to_owned()),
    };
    match &snarl[node] {
        Node::SequenceInput { twists, preview } => {
            let gray = *preview == Preview::Gray && !connected(snarl, node, 0);
            let default = if gray { "Gray" } else { "Solved" };
            Ok(Scene {
                start: state(eval.input(node, 0)?)?,
                start_label: source_label(snarl, node, 0, default),
                twists: twists.clone(),
                editable: true,
                gray,
            })
        }
        Node::View { preview } => {
            let gray = *preview == Preview::Gray && !connected(snarl, node, 0);
            let default = if gray { "Gray" } else { "Solved" };
            Ok(Scene {
                start: state(eval.input(node, 0)?)?,
                start_label: source_label(snarl, node, 0, default),
                twists: sequence(eval.input(node, 1)?)?,
                editable: false,
                gray,
            })
        }
        _ => Err("Connect it to a View or Info node to see it".to_owned()),
    }
}

/// The graph a new workspace starts with, to show how nodes connect: a sequence
/// viewed on solved, and the state it reaches inverted and described.
pub fn starter() -> Snarl<Node> {
    let mut g = Snarl::new();
    let typed = g.insert_node(
        pos2(0.0, 0.0),
        Node::SequenceInput {
            twists: hypersolve_core::notation::parse_sequence("RU UF RU' UF'")
                .expect("valid twists"),
            preview: Preview::Solved,
        },
    );
    let solved = g.insert_node(pos2(0.0, 120.0), Node::SolvedState);
    let view = g.insert_node(
        pos2(240.0, 0.0),
        Node::View {
            preview: Preview::Solved,
        },
    );
    let apply = g.insert_node(pos2(240.0, 120.0), Node::Apply);
    let invert = g.insert_node(pos2(400.0, 120.0), Node::Invert);
    let info = g.insert_node(pos2(560.0, 120.0), Node::Info);
    let wire = |g: &mut Snarl<Node>, from, output, to, input| {
        g.connect(OutPinId { node: from, output }, InPinId { node: to, input });
    };
    wire(&mut g, solved, 0, view, 0);
    wire(&mut g, typed, 0, view, 1);
    wire(&mut g, solved, 0, apply, 0);
    wire(&mut g, typed, 0, apply, 1);
    wire(&mut g, apply, 0, invert, 0);
    wire(&mut g, invert, 0, info, 0);
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::notation::parse_sequence;

    fn find(g: &Snarl<Node>, f: impl Fn(&Node) -> bool) -> NodeId {
        g.node_ids().find(|(_, n)| f(n)).unwrap().0
    }

    #[test]
    fn starter_views_play_and_edit() {
        let mut g = starter();
        let view = find(&g, |n| matches!(n, Node::View { .. }));
        let s = scene(&g, view).unwrap();
        assert_eq!(s.start_label, "Solved state");
        assert_eq!(s.twists, parse_sequence("RU UF RU' UF'").unwrap());
        assert!(!s.editable && !s.gray);
        let input = find(&g, |n| matches!(n, Node::SequenceInput { .. }));
        let s = scene(&g, input).unwrap();
        assert!(s.editable && !s.gray);
        assert_eq!(
            (s.start, s.start_label.as_str()),
            (Oracle::SOLVED, "Solved")
        );
        // Gray only when nothing is connected to view the twists on.
        if let Node::SequenceInput { preview, .. } = &mut g[input] {
            *preview = Preview::Gray;
        }
        assert!(scene(&g, input).unwrap().gray);
        let solved = find(&g, |n| *n == Node::SolvedState);
        g.connect(
            OutPinId {
                node: solved,
                output: 0,
            },
            InPinId {
                node: input,
                input: 0,
            },
        );
        let s = scene(&g, input).unwrap();
        assert!(!s.gray);
        assert_eq!(s.start_label, "Solved state");
        let apply = find(&g, |n| *n == Node::Apply);
        // Operations have no scene of their own.
        assert!(scene(&g, apply).is_err());
        assert!(!has_view(&g[apply]) && has_view(&g[input]));
    }
}
