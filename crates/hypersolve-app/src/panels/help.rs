//! The Help window: what every control does.

use eframe::egui;

/// Sections of (title, [(what, how)]).
const SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Puzzle",
        &[
            (
                "Twist a cell",
                "Hover the cell, then click a face, edge or corner of its gizmo. Left-click turns clockwise as seen from that part.",
            ),
            (
                "Turn back",
                "Right-click. Settings → Mouse can swap the buttons.",
            ),
            ("Half turn", "Middle-click a face of the gizmo."),
            ("Turn the whole puzzle", "Shift-click the gizmo."),
            (
                "Bring a cell to the middle",
                "Ctrl-click one of its stickers.",
            ),
            (
                "Camera",
                "Drag to orbit, scroll to zoom, double-click empty space to reset.",
            ),
            (
                "Recorded rotations",
                "Turning the camera, by dragging or Ctrl-click, records the nearest whole-puzzle rotation. Until your next twist it keeps updating, and turning back removes it. Double-click resets the view without recording.",
            ),
            (
                "",
                "Only a Sequence input's view can be twisted. A View node just plays.",
            ),
        ],
    ),
    (
        "Graph",
        &[
            ("Add a node", "Right-click empty space."),
            ("Remove or duplicate", "Right-click the node."),
            ("Connect", "Drag from an output pin to an input pin."),
            (
                "Pin colors",
                "Blue: state. Orange: sequence. Purple: symmetry. Gray: any.",
            ),
            (
                "Unconnected inputs",
                "A state defaults to solved, a sequence to empty. A Transform uses the symmetry in its settings.",
            ),
            (
                "Select",
                "Click a node to edit its settings on the right. Inputs, View and Info also show in the middle.",
            ),
            ("Pan and zoom", "Drag empty space; Ctrl+scroll to zoom."),
        ],
    ),
    (
        "Nodes",
        &[
            (
                "Sequence input",
                "Twists typed in its settings or made in its view. Wire a state into it to see them on that state; it doesn't change the output.",
            ),
            (
                "Paint input",
                "A state copied from a real puzzle, sticker by sticker.",
            ),
            (
                "Symmetry input",
                "One of the 384 rotations and reflections of 4D space.",
            ),
            ("Apply", "Plays a sequence on a state."),
            ("Invert", "Inverts a state, sequence or symmetry."),
            (
                "Transform",
                "Applies a symmetry to a state, sequence or symmetry: s · x · s⁻¹.",
            ),
            (
                "Combine",
                "Composes two symmetries: first, then the second.",
            ),
            (
                "Simplify",
                "Rewrites a sequence in the solver's moves, merging and canceling twists.",
            ),
            (
                "Solve",
                "Fast finds a short solution and keeps improving it until the time limit. Optimal finds the shortest and proves it, which can take minutes. Click a solution in its settings to output it.",
            ),
            ("View", "Shows a state, or a sequence played on it."),
            ("Info", "Shows facts about a state, sequence or symmetry."),
        ],
    ),
    (
        "Painting",
        &[
            (
                "Paint",
                "Pick a color (or press R L U D F B O I) and click stickers.",
            ),
            ("Erase", "Right-click a sticker, or press E for the eraser."),
            (
                "Forced colors",
                "Colors with only one possibility are shown pale and count toward the state. Fill in forced paints them.",
            ),
            (
                "Errors",
                "The status line names the problem and outlines the pieces involved in red.",
            ),
        ],
    ),
    (
        "Timeline",
        &[
            (
                "Move the caret",
                "Click or drag on the line; ← and →; Home and End.",
            ),
            ("Play", "Space."),
            (
                "Edit",
                "In a Sequence input, twists go in at the caret. Backspace and Delete remove twists, or the selection.",
            ),
            ("Undo", "Ctrl+Z, and Ctrl+Shift+Z to redo."),
            ("Select and copy", "Shift-click or Shift-drag, then Ctrl+C."),
        ],
    ),
    (
        "Notation",
        &[
            (
                "Twists",
                "Cell, then the part it turns about: RU (quarter turn about R's U face), RUF (half turn about an edge), RUFO (third turn about a corner). ' reverses; 2 doubles a quarter turn.",
            ),
            (
                "Layers",
                "{2}RU turns the second layer; {1-2}RU turns both, which rotates the whole puzzle.",
            ),
            (
                "Rotations",
                "Whole-puzzle rotations are written as a plane: xy turns +x to +y (R to U), xy2 is the half turn, and yx undoes xy. Axes: x is R, y is U, z is F, w is O. A rotation that isn't in one plane is written as two, e.g. xy zw.",
            ),
            (
                "Input",
                "Standard and MC4D notation are both accepted, even mixed. Twists are always shown in Standard.",
            ),
        ],
    ),
];

pub fn window(ctx: &egui::Context, open: &mut bool) {
    egui::Window::new("Help")
        .collapsible(false)
        .open(open)
        .default_width(520.0)
        .default_height(520.0)
        .vscroll(true)
        .show(ctx, |ui| {
            for (title, rows) in SECTIONS {
                ui.add_space(4.0);
                ui.heading(*title);
                egui::Grid::new(title)
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for (what, how) in *rows {
                            ui.strong(*what);
                            ui.add(egui::Label::new(*how).wrap());
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
            }
        });
}
