//! The panels around the puzzle view.

pub mod ends;
pub mod facts;
pub mod help;
pub mod paint;
pub mod paths;
pub mod results;
pub mod settings;
pub mod text;
pub mod timeline;

use eframe::egui::{InputState, Key, Modifiers as M};

/// Whether the keys to undo and redo were pressed.
pub fn undo_redo_keys(i: &mut InputState) -> (bool, bool) {
    let redo = i.consume_key(M::COMMAND | M::SHIFT, Key::Z) || i.consume_key(M::COMMAND, Key::Y);
    (i.consume_key(M::COMMAND, Key::Z), redo)
}
