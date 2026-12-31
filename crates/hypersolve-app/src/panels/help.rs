//! The Help window: what every control does.

use eframe::egui;

/// Sections of (title, [(what, how)]).
const SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Finding paths",
        &[
            (
                "From and To",
                "Click one to edit it: type or paste twists, or turn the puzzle. The twists follow a solved, painted or random start.",
            ),
            (
                "Find paths",
                "Looks for twists that lead from one to the other. With To solved, that solves From.",
            ),
            (
                "Solve only some of it",
                "Choose Painted in To and paint only what you want. Blank stickers can be any color, and the puzzle can end up held any way; the path ends with the rotation that makes it look as painted. The distance is to the nearest state that does.",
            ),
            (
                "Solve a pattern",
                "Leave blanks in From, for example to orient pieces without caring which is which. A path starts from one state that looks like From, with the colors that aren't painted or forced shown pale, and the shortest is over all of them. With other colors there, the same twists still bring the stickers you painted to the same places, but the pale ones may end up differently. Both From and To can have blanks: then the painted stickers of the two have to fit on one puzzle when the path is done.",
            ),
            (
                "Keep a pattern",
                "Paint the same in From and To and ask for more than one path. The first does nothing. The others change what is blank and bring back what is painted, such as moving the last pieces without turning them. Paint every sticker that has to stay: a blank one of the same color may take the place of one you painted.",
            ),
            (
                "Distance",
                "The length of the shortest path. The solver lowers the top of the range and the exhaustive search raises the bottom. When they meet, the path is optimal. For far apart states that can take too long to happen.",
            ),
            (
                "Shorten",
                "Looks for fewer twists that do the same: From becomes their start and To their end.",
            ),
            (
                "Random",
                "The state is worked out from the seed, so anyone with the seed gets the same one. To make a scramble, set From to Solved and To to Random, with no twists after either. To check one, put its twists in From and only its seed in To: they should be the same state.",
            ),
            (
                "Results",
                "Click a path to play it. Continue from here adds the twists so far to From.",
            ),
        ],
    ),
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
                "Drag to turn it any way, scroll to zoom, double-click empty space to reset.",
            ),
            (
                "Recorded rotations",
                "Turning the camera, by dragging or Ctrl-click, records the nearest whole-puzzle rotation. Until your next twist it keeps updating, and turning back removes it. With twists after the caret nothing is recorded, so you can look around in the middle of a sequence. Going past a rotation in the timeline straightens the view. Double-click resets the view without recording.",
            ),
        ],
    ),
    (
        "Painting",
        &[
            (
                "Paint",
                "Pick a color (or press R L U D F B O I) and click stickers.",
            ),
            (
                "As solved",
                "Paints the colors of a solved puzzle (or press S). A click can paint a sticker, a whole piece, the eight stickers on a cell, or its layer: the eight pieces that have them.",
            ),
            ("Erase", "Right-click, or press E for the eraser."),
            (
                "Start from a state",
                "Edit → Make into a painting paints what an end looks like after its twists, to erase what doesn't matter. While painting, Copy From or Copy To paints what the other end looks like.",
            ),
            ("Undo", "Ctrl+Z, and Ctrl+Shift+Z to redo."),
            (
                "The hidden cell",
                "One cell is never drawn, O at first. The button above the puzzle brings it to the middle, and so does Ctrl-click for any other.",
            ),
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
                "In From and To, twisting the puzzle goes on from the caret and drops the twists after it. Undo brings them back. Backspace and Delete remove twists, or the selection, and keep the rest. To put twists in the middle, type them in the box.",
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
