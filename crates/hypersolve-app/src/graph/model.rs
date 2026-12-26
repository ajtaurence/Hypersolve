//! The graph's nodes, the values on their wires, and evaluation.
//!
//! Values are states (physical, as `Oracle`s), sequences (physical twists) and
//! symmetries (rotations and reflections of 4-space). Every node is a pure function
//! of its inputs and its own settings, so evaluation just walks back along the
//! wires, caching each output for the frame.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::stickers::{Deduction, N_STICKERS, Painting, deduce};
use hypersolve_core::{SignedPerm, Twist};
use serde::{Deserialize, Serialize};

use crate::solver::{self, SolveSettings};
use crate::tools::{Form, Pipeline};

/// What a wire carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    State(Oracle),
    Sequence(Vec<Twist>),
    Symmetry(SignedPerm),
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Value::State(_) => Kind::State,
            Value::Sequence(_) => Kind::Sequence,
            Value::Symmetry(_) => Kind::Symmetry,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    State,
    Sequence,
    Symmetry,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::State => "state",
            Kind::Sequence => "sequence",
            Kind::Symmetry => "symmetry",
        }
    }
}

/// What an input accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accepts {
    /// One kind, with the node's default when nothing is connected.
    Kind(Kind),
    /// Any kind, with no default.
    Any,
}

/// A symmetry as the node settings store it: axis `i` goes to `±perm[i]` (minus
/// where bit `i` of `neg` is set). It may not be a permutation while being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AxisMap {
    pub perm: [u8; 4],
    pub neg: u8,
}

impl AxisMap {
    pub const IDENTITY: AxisMap = AxisMap {
        perm: [0, 1, 2, 3],
        neg: 0,
    };

    /// The reflection through the hyperplane normal to `axis`.
    pub const fn mirror(axis: usize) -> AxisMap {
        AxisMap {
            perm: [0, 1, 2, 3],
            neg: 1 << axis,
        }
    }

    /// `None` if `perm` is not a permutation.
    pub fn signed_perm(self) -> Option<SignedPerm> {
        SignedPerm::new(self.perm, self.neg)
    }

    /// The preset's name, or "custom".
    pub fn name(self) -> &'static str {
        SYMMETRY_PRESETS
            .iter()
            .find(|(_, m)| *m == self)
            .map_or("custom", |(n, _)| n)
    }
}

/// Named symmetries offered wherever one is set.
pub const SYMMETRY_PRESETS: [(&str, AxisMap); 7] = [
    ("Identity", AxisMap::IDENTITY),
    ("Mirror R ↔ L (x)", AxisMap::mirror(0)),
    ("Mirror U ↔ D (y)", AxisMap::mirror(1)),
    ("Mirror F ↔ B (z)", AxisMap::mirror(2)),
    ("Mirror O ↔ I (w)", AxisMap::mirror(3)),
    (
        "Swap R/L with U/D (x ↔ y)",
        AxisMap {
            perm: [1, 0, 2, 3],
            neg: 0,
        },
    ),
    (
        "Swap R/L with O/I (x ↔ w)",
        AxisMap {
            perm: [3, 1, 2, 0],
            neg: 0,
        },
    ),
];

/// How a Simplify node rewrites.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rewrite {
    /// As the solver's moves, then the rotation they leave.
    Canonical,
    /// Canonical, with twists of the same cell merged and canceled.
    Simplified,
}

/// What a Sequence input's editor shows the twists on when no state is connected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preview {
    /// The solved colors.
    #[default]
    Solved,
    /// No colors: only the twists matter.
    Gray,
}

/// Whether a node is where values are entered, works on its inputs, or shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Input,
    Operation,
    /// View and Info: no outputs; selecting one shows its inputs in the middle.
    Display,
}

/// A node of the graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    /// Twists you type or make by hand. A connected state is only what the editor
    /// shows them on; without one, `preview` says what it shows.
    SequenceInput {
        #[serde(with = "twists_text")]
        twists: Vec<Twist>,
        #[serde(default)]
        preview: Preview,
    },
    /// The solved state.
    SolvedState,
    /// A state painted sticker by sticker, as on a real puzzle.
    PaintInput {
        #[serde(with = "painting_text")]
        painting: Painting,
        /// Show forced colors while painting (the output always uses them).
        live_fill: bool,
    },
    /// A symmetry you pick.
    SymmetryInput { map: AxisMap },
    /// A sequence applied to a state.
    Apply,
    /// The inverse of a state, sequence or symmetry.
    Invert,
    /// A value seen through a symmetry: mirrored or reoriented. `symmetry` is used
    /// when no symmetry is connected.
    Transform { symmetry: AxisMap },
    /// Two symmetries, one after the other.
    Combine,
    /// A sequence rewritten as the solver's moves, optionally merged.
    Simplify {
        rewrite: Rewrite,
        keep_rotation: bool,
    },
    /// Solutions of a state, searched for in the background. `pick` chooses among
    /// several (shortest first); the output is the best until one is picked.
    Solve {
        settings: SolveSettings,
        #[serde(default)]
        pick: usize,
    },
    /// Shows a state, or a sequence played on it, in the middle. Without a state,
    /// `preview` says what it shows.
    View {
        #[serde(default)]
        preview: Preview,
    },
    /// Shows everything known about a value in the middle.
    Info,
}

/// An entry of the add menu: name, a tooltip (empty if the name says it all), and a
/// new node.
pub type CatalogEntry = (&'static str, &'static str, fn() -> Node);

/// Every kind of node, for the add menu.
pub const CATALOG: &[CatalogEntry] = &[
    (
        "Sequence input",
        "Type twists, or make them in the view",
        || Node::SequenceInput {
            twists: Vec::new(),
            preview: Preview::Solved,
        },
    ),
    ("Solved state", "", || Node::SolvedState),
    (
        "Paint input",
        "Copy a real puzzle's colors sticker by sticker",
        || Node::PaintInput {
            painting: [None; N_STICKERS],
            live_fill: true,
        },
    ),
    (
        "Symmetry input",
        "A rotation or reflection of 4D space",
        || Node::SymmetryInput {
            map: AxisMap::mirror(0),
        },
    ),
    ("Apply", "", || Node::Apply),
    ("Invert", "", || Node::Invert),
    (
        "Transform",
        "Mirror or reorient a state, sequence or symmetry",
        || Node::Transform {
            symmetry: AxisMap::mirror(0),
        },
    ),
    ("Combine", "Compose two symmetries", || Node::Combine),
    ("Simplify", "Merge and cancel twists", || Node::Simplify {
        rewrite: Rewrite::Simplified,
        keep_rotation: true,
    }),
    ("Solve", "", || Node::Solve {
        settings: SolveSettings::default(),
        pick: 0,
    }),
    ("View", "", || Node::View {
        preview: Preview::Solved,
    }),
    ("Info", "", || Node::Info),
];

impl Node {
    pub fn title(&self) -> &'static str {
        match self {
            Node::SequenceInput { .. } => "Sequence input",
            Node::SolvedState => "Solved state",
            Node::PaintInput { .. } => "Paint input",
            Node::SymmetryInput { .. } => "Symmetry input",
            Node::Apply => "Apply",
            Node::Invert => "Invert",
            Node::Transform { .. } => "Transform",
            Node::Combine => "Combine",
            Node::Simplify { .. } => "Simplify",
            Node::Solve { .. } => "Solve",
            Node::View { .. } => "View",
            Node::Info => "Info",
        }
    }

    pub fn category(&self) -> Category {
        match self {
            Node::SequenceInput { .. }
            | Node::SolvedState
            | Node::PaintInput { .. }
            | Node::SymmetryInput { .. } => Category::Input,
            Node::View { .. } | Node::Info => Category::Display,
            _ => Category::Operation,
        }
    }

    /// The inputs: (name, what each accepts).
    pub fn inputs(&self) -> &'static [(&'static str, Accepts)] {
        match self {
            Node::PaintInput { .. } | Node::SymmetryInput { .. } | Node::SolvedState => &[],
            Node::SequenceInput { .. } => &[("view on", Accepts::Kind(Kind::State))],
            Node::View { .. } => &[
                ("state", Accepts::Kind(Kind::State)),
                ("sequence", Accepts::Kind(Kind::Sequence)),
            ],
            Node::Info => &[("input", Accepts::Any)],
            Node::Solve { .. } => &[("state", Accepts::Kind(Kind::State))],
            Node::Apply => &[
                ("state", Accepts::Kind(Kind::State)),
                ("sequence", Accepts::Kind(Kind::Sequence)),
            ],
            Node::Invert => &[("input", Accepts::Any)],
            Node::Transform { .. } => &[
                ("input", Accepts::Any),
                ("symmetry", Accepts::Kind(Kind::Symmetry)),
            ],
            Node::Combine => &[
                ("first", Accepts::Kind(Kind::Symmetry)),
                ("then", Accepts::Kind(Kind::Symmetry)),
            ],
            Node::Simplify { .. } => &[("sequence", Accepts::Kind(Kind::Sequence))],
        }
    }

    /// A label for input `i`, where its color doesn't say what it is.
    pub fn input_label(&self, i: usize) -> Option<&'static str> {
        match (self, i) {
            (Node::SequenceInput { .. }, 0) => Some("view on"),
            (Node::Combine, 0) => Some("first"),
            (Node::Combine, 1) => Some("then"),
            _ => None,
        }
    }

    /// The value input `i` takes when nothing is connected, and what the node calls
    /// it; `None` for inputs that must be connected.
    pub fn input_default(&self, i: usize) -> Option<(Value, &'static str)> {
        let (_, accepts) = self.inputs()[i];
        let Accepts::Kind(kind) = accepts else {
            return None;
        };
        Some(match (self, kind) {
            (Node::Transform { symmetry }, Kind::Symmetry) => {
                (Value::Symmetry(symmetry.signed_perm()?), symmetry.name())
            }
            (
                Node::SequenceInput {
                    preview: Preview::Gray,
                    ..
                }
                | Node::View {
                    preview: Preview::Gray,
                },
                Kind::State,
            ) => (Value::State(Oracle::SOLVED), "gray"),
            (_, Kind::State) => (Value::State(Oracle::SOLVED), "solved"),
            (Node::View { .. }, Kind::Sequence) => (Value::Sequence(Vec::new()), "none"),
            (_, Kind::Sequence) => (Value::Sequence(Vec::new()), "empty"),
            (_, Kind::Symmetry) => (Value::Symmetry(SignedPerm::IDENTITY), "identity"),
        })
    }

    /// The outputs: (name, kind; `None` when it follows an input).
    pub fn outputs(&self) -> &'static [(&'static str, Option<Kind>)] {
        match self {
            Node::SequenceInput { .. } => &[("sequence", Some(Kind::Sequence))],
            Node::SolvedState | Node::PaintInput { .. } | Node::Apply => {
                &[("state", Some(Kind::State))]
            }
            Node::View { .. } | Node::Info => &[],
            Node::SymmetryInput { .. } | Node::Combine => &[("symmetry", Some(Kind::Symmetry))],
            Node::Invert => &[("inverse", None)],
            Node::Transform { .. } => &[("image", None)],
            Node::Simplify { .. } => &[("sequence", Some(Kind::Sequence))],
            Node::Solve { .. } => &[("solution", Some(Kind::Sequence))],
        }
    }
}

/// [`deduce`], remembered: the graph is evaluated several times a frame.
pub fn deduced(painting: &Painting) -> Deduction {
    static CACHE: Mutex<Option<HashMap<Painting, Deduction>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(d) = cache.get(painting) {
        return d.clone();
    }
    if cache.len() > 64 {
        cache.clear();
    }
    let d = deduce(painting);
    cache.insert(*painting, d.clone());
    d
}

/// The state a painting shows, with forced colors filled in, or what is missing
/// or wrong.
pub fn painted_state(painting: &Painting) -> Result<Oracle, String> {
    let d = deduced(painting);
    if let Some(e) = d.problem {
        return Err(capitalized(&e.to_string()));
    }
    let left = d.colors.iter().filter(|c| c.is_none()).count();
    if left > 0 {
        return Err(format!(
            "{left} sticker{} still to paint",
            if left == 1 { "" } else { "s" }
        ));
    }
    let colors = d.colors.map(|c| c.expect("all painted"));
    Oracle::from_stickers(&colors).map_err(|e| capitalized(&e.to_string()))
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

pub type Output = Result<Value, String>;

/// Evaluates outputs, caching them, for one frame of one graph.
pub struct Eval<'a> {
    snarl: &'a Snarl<Node>,
    memo: HashMap<OutPinId, Output>,
    visiting: HashSet<NodeId>,
}

impl<'a> Eval<'a> {
    pub fn new(snarl: &'a Snarl<Node>) -> Eval<'a> {
        Eval {
            snarl,
            memo: HashMap::new(),
            visiting: HashSet::new(),
        }
    }

    /// The value on input `i` of `node`: its wire's, or the node's default.
    pub fn input(&mut self, node: NodeId, i: usize) -> Output {
        let remote = self
            .snarl
            .in_pin(InPinId { node, input: i })
            .remotes
            .first()
            .copied();
        let n = &self.snarl[node];
        let (name, accepts) = n.inputs()[i];
        let value = match remote {
            Some(out) => self.output(out)?,
            None => {
                return n
                    .input_default(i)
                    .map(|(v, _)| v)
                    .ok_or_else(|| match accepts {
                        Accepts::Any => format!("connect its {name}"),
                        // Only a symmetry setting can be invalid.
                        Accepts::Kind(_) => format!("its {name} sends two axes to the same place"),
                    });
            }
        };
        match accepts {
            Accepts::Kind(kind) if value.kind() != kind => {
                Err(format!("its {name} must be a {}", kind.name()))
            }
            _ => Ok(value),
        }
    }

    pub fn output(&mut self, pin: OutPinId) -> Output {
        if let Some(v) = self.memo.get(&pin) {
            return v.clone();
        }
        if !self.visiting.insert(pin.node) {
            return Err("the graph has a loop".to_owned());
        }
        let v = self.compute(pin);
        self.visiting.remove(&pin.node);
        self.memo.insert(pin, v.clone());
        v
    }

    fn compute(&mut self, pin: OutPinId) -> Output {
        let node = pin.node;
        let state = |v: Value| match v {
            Value::State(o) => o,
            _ => unreachable!("checked by input()"),
        };
        let sequence = |v: Value| match v {
            Value::Sequence(s) => s,
            _ => unreachable!("checked by input()"),
        };
        let symmetry = |v: Value| match v {
            Value::Symmetry(s) => s,
            _ => unreachable!("checked by input()"),
        };
        Ok(match &self.snarl[node] {
            Node::SequenceInput { twists, .. } => Value::Sequence(twists.clone()),
            Node::SolvedState => Value::State(Oracle::SOLVED),
            Node::Solve { settings, pick } => {
                let o = state(self.input(node, 0)?);
                let status = solver::poll(node, o.to_cube(), *settings);
                let chosen = status
                    .solutions
                    .get(*pick)
                    .or(status.solutions.first())
                    .ok_or_else(|| status.waiting())?;
                // The solver's moves keep the reference piece still; as physical
                // twists they turn the puzzle as it is held.
                let frame = o.pieces[15];
                Value::Sequence(chosen.iter().map(|m| m.twist().conjugated(frame)).collect())
            }
            Node::View { .. } | Node::Info => return Err("it has no outputs".to_owned()),
            Node::PaintInput { painting, .. } => Value::State(painted_state(painting)?),
            Node::SymmetryInput { map } => Value::Symmetry(
                map.signed_perm()
                    .ok_or("its symmetry sends two axes to the same place")?,
            ),
            Node::Apply => {
                let mut o = state(self.input(node, 0)?);
                for t in sequence(self.input(node, 1)?) {
                    o.twist(t);
                }
                Value::State(o)
            }
            Node::Invert => match self.input(node, 0)? {
                Value::State(o) => Value::State(o.inverse()),
                Value::Sequence(s) => Value::Sequence(s.iter().rev().map(Twist::inverse).collect()),
                Value::Symmetry(s) => Value::Symmetry(s.inverse()),
            },
            Node::Transform { .. } => {
                let s = symmetry(self.input(node, 1)?);
                match self.input(node, 0)? {
                    Value::State(o) => Value::State(o.conjugate(s)),
                    Value::Sequence(seq) => {
                        Value::Sequence(seq.iter().map(|t| t.conjugated(s)).collect())
                    }
                    Value::Symmetry(t) => Value::Symmetry(s.compose(t).compose(s.inverse())),
                }
            }
            Node::Combine => {
                let first = symmetry(self.input(node, 0)?);
                let then = symmetry(self.input(node, 1)?);
                Value::Symmetry(then.compose(first))
            }
            Node::Simplify {
                rewrite,
                keep_rotation,
            } => {
                let pipeline = Pipeline {
                    form: match rewrite {
                        Rewrite::Canonical => Form::Canonical,
                        Rewrite::Simplified => Form::Simplified,
                    },
                    keep_rotation: *keep_rotation,
                    ..Pipeline::default()
                };
                Value::Sequence(pipeline.twists(&sequence(self.input(node, 0)?)))
            }
        })
    }
}

/// The kind an output carries, if it can be told without evaluating (an Invert's
/// follows its input).
pub fn output_kind(snarl: &Snarl<Node>, pin: OutPinId) -> Option<Kind> {
    output_kind_inner(snarl, pin, 0)
}

fn output_kind_inner(snarl: &Snarl<Node>, pin: OutPinId, depth: usize) -> Option<Kind> {
    if depth > 64 {
        return None;
    }
    let n = &snarl[pin.node];
    match n.outputs().get(pin.output)?.1 {
        Some(kind) => Some(kind),
        None => {
            let remote = snarl
                .in_pin(InPinId {
                    node: pin.node,
                    input: 0,
                })
                .remotes
                .first()
                .copied()?;
            output_kind_inner(snarl, remote, depth + 1)
        }
    }
}

/// Whether `node`'s outputs depend on `on` (or it is `on`), so wiring `node` into
/// `on` would make a loop.
pub fn depends_on(snarl: &Snarl<Node>, node: NodeId, on: NodeId) -> bool {
    let mut stack = vec![node];
    let mut seen = HashSet::new();
    while let Some(n) = stack.pop() {
        if n == on {
            return true;
        }
        if seen.insert(n) {
            for i in 0..snarl[n].inputs().len() {
                let pin = snarl.in_pin(InPinId { node: n, input: i });
                stack.extend(pin.remotes.iter().map(|r| r.node));
            }
        }
    }
    false
}

/// A symmetry's axis images, e.g. "x→−x y→y z→z w→w".
pub fn describe_symmetry(s: SignedPerm) -> String {
    const AXES: [&str; 4] = ["x", "y", "z", "w"];
    (0..4)
        .map(|i| {
            let (axis, sign) = s.image(i);
            format!(
                "{}→{}{}",
                AXES[i],
                if sign < 0 { "−" } else { "" },
                AXES[axis]
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A rotation as a whole-puzzle rotation in notation, if it is one.
pub fn rotation_notation(s: SignedPerm) -> Option<String> {
    s.is_rotation()
        .then(|| hypersolve_core::notation::format_rotation(s))
}

/// Paintings kept as text in saved graphs: a cell letter per sticker, `.` for
/// none.
mod painting_text {
    use hypersolve_core::Face;
    use hypersolve_core::stickers::{N_STICKERS, Painting};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(p: &Painting, s: S) -> Result<S::Ok, S::Error> {
        let text: String = p.iter().map(|c| c.map_or('.', Face::symbol)).collect();
        s.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Painting, D::Error> {
        let text = String::deserialize(d)?;
        let cells: Vec<Option<Face>> = text
            .chars()
            .map(|c| match c {
                '.' => Ok(None),
                c => Face::from_symbol(c).map(Some).ok_or(c),
            })
            .collect::<Result<_, _>>()
            .map_err(|c| serde::de::Error::custom(format!("bad sticker {c:?}")))?;
        cells.try_into().map_err(|v: Vec<_>| {
            serde::de::Error::custom(format!("{} stickers, not {N_STICKERS}", v.len()))
        })
    }
}

/// Twists kept as text in saved graphs.
mod twists_text {
    use hypersolve_core::Twist;
    use hypersolve_core::notation::parse_sequence;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::state::format_twists;

    pub fn serialize<S: Serializer>(twists: &[Twist], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format_twists(twists))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Twist>, D::Error> {
        let text = String::deserialize(d)?;
        parse_sequence(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;
    use egui::pos2;
    use hypersolve_core::notation::parse_sequence;

    fn seq(text: &str) -> Vec<Twist> {
        parse_sequence(text).unwrap()
    }

    fn input(text: &str) -> Node {
        Node::SequenceInput {
            twists: seq(text),
            preview: Preview::Solved,
        }
    }

    /// The state `seq`'s sequence reaches from solved, through a new Apply.
    fn st(g: &mut Snarl<Node>, seq: NodeId) -> OutPinId {
        let apply = add(g, Node::Apply);
        g.connect(out(seq, 0), inp(apply, 1));
        out(apply, 0)
    }

    fn reach(text: &str) -> Oracle {
        let mut o = Oracle::SOLVED;
        for t in seq(text) {
            o.twist(t);
        }
        o
    }

    fn out(node: NodeId, output: usize) -> OutPinId {
        OutPinId { node, output }
    }

    fn inp(node: NodeId, input: usize) -> InPinId {
        InPinId { node, input }
    }

    fn add(g: &mut Snarl<Node>, n: Node) -> NodeId {
        g.insert_node(pos2(0.0, 0.0), n)
    }

    const A: &str = "RU LF2 {1-2}RU' OB IUF";
    const B: &str = "UF RO' DB2";

    #[test]
    fn sequence_inputs_give_only_their_twists() {
        let mut g = Snarl::new();
        let a = add(&mut g, input(A));
        let b = add(&mut g, input(B));
        let solved = add(&mut g, Node::SolvedState);
        assert_eq!(Eval::new(&g).output(out(a, 0)), Ok(Value::Sequence(seq(A))));
        assert_eq!(
            Eval::new(&g).output(out(solved, 0)),
            Ok(Value::State(Oracle::SOLVED))
        );
        // A state to view the twists on changes nothing downstream.
        let sa = st(&mut g, a);
        g.connect(sa, inp(b, 0));
        assert_eq!(Eval::new(&g).output(out(b, 0)), Ok(Value::Sequence(seq(B))));
        assert_eq!(Eval::new(&g).output(sa), Ok(Value::State(reach(A))));
        assert!(output_kind(&g, out(b, 0)) == Some(Kind::Sequence));
        // Display nodes have no outputs, and say what they take by default.
        let view = |preview| Node::View { preview };
        assert!(view(Preview::Solved).outputs().is_empty() && Node::Info.outputs().is_empty());
        assert_eq!(view(Preview::Solved).input_default(1).unwrap().1, "none");
        assert_eq!(view(Preview::Gray).input_default(0).unwrap().1, "gray");
        let gray = Node::SequenceInput {
            twists: Vec::new(),
            preview: Preview::Gray,
        };
        assert_eq!(gray.input_default(0).unwrap().1, "gray");
    }

    #[test]
    fn apply_defaults_to_solved_and_chains() {
        let mut g = Snarl::new();
        let a = add(&mut g, input(A));
        let b = add(&mut g, input(B));
        let first = add(&mut g, Node::Apply);
        let second = add(&mut g, Node::Apply);
        g.connect(out(a, 0), inp(first, 1));
        g.connect(out(first, 0), inp(second, 0));
        g.connect(out(b, 0), inp(second, 1));
        let mut e = Eval::new(&g);
        assert_eq!(e.output(out(first, 0)), Ok(Value::State(reach(A))));
        let ab = format!("{A} {B}");
        assert_eq!(e.output(out(second, 0)), Ok(Value::State(reach(&ab))));
    }

    #[test]
    fn invert_takes_any_kind() {
        let mut g = Snarl::new();
        let a = add(&mut g, input(A));
        let inv_seq = add(&mut g, Node::Invert);
        let inv_state = add(&mut g, Node::Invert);
        let sym = add(
            &mut g,
            Node::SymmetryInput {
                map: AxisMap {
                    perm: [1, 2, 0, 3],
                    neg: 0b0100,
                },
            },
        );
        let inv_sym = add(&mut g, Node::Invert);
        let lone = add(&mut g, Node::Invert);
        g.connect(out(a, 0), inp(inv_seq, 0));
        let sa = st(&mut g, a);
        g.connect(sa, inp(inv_state, 0));
        g.connect(out(sym, 0), inp(inv_sym, 0));
        let mut e = Eval::new(&g);
        let Ok(Value::Sequence(s)) = e.output(out(inv_seq, 0)) else {
            panic!()
        };
        let mut o = reach(A);
        for t in s {
            o.twist(t);
        }
        assert_eq!(o, Oracle::SOLVED);
        assert_eq!(
            e.output(out(inv_state, 0)),
            Ok(Value::State(reach(A).inverse()))
        );
        let (Ok(Value::Symmetry(s)), Ok(Value::Symmetry(t))) =
            (e.output(out(sym, 0)), e.output(out(inv_sym, 0)))
        else {
            panic!()
        };
        assert_eq!(s.compose(t), SignedPerm::IDENTITY);
        assert!(e.output(out(lone, 0)).is_err());
        assert_eq!(output_kind(&g, out(inv_seq, 0)), Some(Kind::Sequence));
        assert_eq!(output_kind(&g, out(inv_state, 0)), Some(Kind::State));
        assert_eq!(output_kind(&g, out(inv_sym, 0)), Some(Kind::Symmetry));
        assert_eq!(output_kind(&g, out(lone, 0)), None);
    }

    #[test]
    fn wrong_kinds_and_loops_are_caught() {
        let mut g = Snarl::new();
        let a = add(&mut g, input(A));
        let apply = add(&mut g, Node::Apply);
        // A state where a sequence belongs.
        let sa = st(&mut g, a);
        g.connect(sa, inp(apply, 1));
        let err = Eval::new(&g).output(out(apply, 0)).unwrap_err();
        assert!(err.contains("sequence"), "{err}");
        // A loop: two Inverts feeding each other.
        let i1 = add(&mut g, Node::Invert);
        let i2 = add(&mut g, Node::Invert);
        g.connect(out(i1, 0), inp(i2, 0));
        assert!(depends_on(&g, i2, i1) && !depends_on(&g, i1, i2));
        g.connect(out(i2, 0), inp(i1, 0));
        assert!(Eval::new(&g).output(out(i1, 0)).is_err());
    }

    #[test]
    fn transforms_commute_with_applying() {
        // Transforming a sequence and then applying it reaches the transformed state.
        for (name, sym) in SYMMETRY_PRESETS {
            let mut g = Snarl::new();
            let a = add(&mut g, input(A));
            let of_state = add(&mut g, Node::Transform { symmetry: sym });
            let of_seq = add(&mut g, Node::Transform { symmetry: sym });
            let apply_image = add(&mut g, Node::Apply);
            let sa = st(&mut g, a);
            g.connect(sa, inp(of_state, 0));
            g.connect(out(a, 0), inp(of_seq, 0));
            g.connect(out(of_seq, 0), inp(apply_image, 1));
            let mut e = Eval::new(&g);
            let image = e.output(out(of_state, 0)).unwrap();
            assert_eq!(e.output(out(apply_image, 0)).unwrap(), image, "{name}");
            assert_eq!(
                image == Value::State(reach(A)),
                sym == AxisMap::IDENTITY,
                "{name}"
            );
        }
        // A symmetry setting that is not a permutation is an error, not a panic.
        let mut g = Snarl::new();
        let t = add(
            &mut g,
            Node::Transform {
                symmetry: AxisMap {
                    perm: [0, 0, 2, 3],
                    neg: 0,
                },
            },
        );
        let a = add(&mut g, input(A));
        g.connect(out(a, 0), inp(t, 0));
        assert!(Eval::new(&g).output(out(t, 0)).is_err());
    }

    #[test]
    fn symmetries_combine_and_transform() {
        let mut g = Snarl::new();
        let a = add(&mut g, input(A));
        let mx = add(
            &mut g,
            Node::SymmetryInput {
                map: AxisMap::mirror(0),
            },
        );
        let swap = add(
            &mut g,
            Node::SymmetryInput {
                map: SYMMETRY_PRESETS[5].1,
            },
        );
        let both = add(&mut g, Node::Combine);
        g.connect(out(mx, 0), inp(both, 0));
        g.connect(out(swap, 0), inp(both, 1));
        // Transforming by the combination is transforming by each in turn.
        let by_both = add(
            &mut g,
            Node::Transform {
                symmetry: AxisMap::IDENTITY,
            },
        );
        let sa = st(&mut g, a);
        g.connect(sa, inp(by_both, 0));
        g.connect(out(both, 0), inp(by_both, 1));
        let first = add(
            &mut g,
            Node::Transform {
                symmetry: AxisMap::IDENTITY,
            },
        );
        let then = add(
            &mut g,
            Node::Transform {
                symmetry: AxisMap::IDENTITY,
            },
        );
        let sa = st(&mut g, a);
        g.connect(sa, inp(first, 0));
        g.connect(out(mx, 0), inp(first, 1));
        g.connect(out(first, 0), inp(then, 0));
        g.connect(out(swap, 0), inp(then, 1));
        let mut e = Eval::new(&g);
        assert_eq!(e.output(out(by_both, 0)), e.output(out(then, 0)));
        // A state symmetry wired into a sequence slot is refused by kind.
        assert_eq!(output_kind(&g, out(both, 0)), Some(Kind::Symmetry));
    }

    #[test]
    fn simplify_keeps_the_state() {
        for rewrite in [Rewrite::Canonical, Rewrite::Simplified] {
            for keep_rotation in [false, true] {
                let mut g = Snarl::new();
                let a = add(&mut g, input(&format!("{A} RU RU'")));
                let simp = add(
                    &mut g,
                    Node::Simplify {
                        rewrite,
                        keep_rotation,
                    },
                );
                let apply = add(&mut g, Node::Apply);
                g.connect(out(a, 0), inp(simp, 0));
                g.connect(out(simp, 0), inp(apply, 1));
                let Ok(Value::State(o)) = Eval::new(&g).output(out(apply, 0)) else {
                    panic!()
                };
                let expected = reach(&format!("{A} RU RU'"));
                if keep_rotation {
                    assert_eq!(o, expected);
                } else {
                    assert_eq!(o.to_cube(), expected.to_cube());
                }
            }
        }
    }

    #[test]
    fn input_nodes_are_named_so() {
        for (name, _, make) in CATALOG {
            let n = make();
            assert_eq!(n.title(), *name);
            // Inputs are named "… input", except the one constant.
            assert_eq!(
                n.category() == Category::Input,
                name.ends_with(" input") || n == Node::SolvedState,
                "{name}"
            );
        }
    }

    #[test]
    fn paintings_give_their_state() {
        let o = reach(A);
        let colors = o.stickers();
        let mut g = Snarl::new();
        let mut painting = colors.map(Some);
        // One sticker blank on each of two pieces: each is forced by the other
        // three on its piece.
        painting[0] = None;
        painting[9] = None;
        let n = add(
            &mut g,
            Node::PaintInput {
                painting,
                live_fill: false,
            },
        );
        assert_eq!(Eval::new(&g).output(out(n, 0)), Ok(Value::State(o)));
        // Too little painted: an error saying how much is left.
        let sparse = add(
            &mut g,
            Node::PaintInput {
                painting: [None; N_STICKERS],
                live_fill: true,
            },
        );
        let err = Eval::new(&g).output(out(sparse, 0)).unwrap_err();
        assert!(err.contains("64 stickers"), "{err}");
    }

    #[test]
    fn graphs_save_and_load() {
        let mut g = Snarl::new();
        let t = add(&mut g, input(A));
        let p = add(
            &mut g,
            Node::PaintInput {
                painting: reach(B).stickers().map(Some),
                live_fill: true,
            },
        );
        let apply = add(&mut g, Node::Apply);
        g.connect(out(p, 0), inp(apply, 0));
        g.connect(out(t, 0), inp(apply, 1));
        // eframe keeps app data as RON.
        let text = ron::ser::to_string(&g).unwrap();
        let back: Snarl<Node> = ron::from_str(&text).unwrap();
        assert_eq!((&back[t], &back[p]), (&g[t], &g[p]));
        assert_eq!(
            Eval::new(&back).output(out(apply, 0)),
            Eval::new(&g).output(out(apply, 0))
        );
    }
}
