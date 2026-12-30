//! The text box for an end's twists.

use eframe::egui;
use hypersolve_core::Twist;
use hypersolve_core::notation::parse_sequence;

use crate::state::format_twists;

/// Keeps what is typed while it doesn't parse, and follows the twists otherwise.
#[derive(Debug, Default)]
pub struct SequenceEditor {
    text: String,
    /// The twists `text` was last set from or parsed to.
    synced: Option<Vec<Twist>>,
    error: Option<String>,
}

impl SequenceEditor {
    /// Whether the text isn't twists, so that `twists` is something older.
    pub fn is_unreadable(&self) -> bool {
        self.error.is_some()
    }

    /// Edits `twists` as text; returns whether the box has the keyboard.
    pub fn ui(&mut self, ui: &mut egui::Ui, id: egui::Id, twists: &mut Vec<Twist>) -> bool {
        // Changed elsewhere (the view, undo): show the new twists, unless typing.
        let typing = ui.memory(|m| m.has_focus(id));
        if self.synced.as_ref() != Some(twists) && !typing {
            self.text = format_twists(twists);
            self.synced = Some(twists.clone());
            self.error = None;
        }
        let edit = egui::TextEdit::singleline(&mut self.text)
            .id(id)
            .hint_text("Type or paste twists, e.g. RU IF2 xw")
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY);
        let response = ui.add(edit);
        if response.changed() {
            match parse_sequence(&self.text) {
                Ok(parsed) => {
                    self.error = None;
                    if parsed != *twists {
                        twists.clone_from(&parsed);
                    }
                    self.synced = Some(parsed);
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if response.lost_focus() && self.error.is_none() {
            // Tidy into the display notation.
            self.text = format_twists(twists);
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        response.has_focus()
    }
}
