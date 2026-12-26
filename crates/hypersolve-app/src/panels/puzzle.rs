//! The text box for a Sequence input's twists, in the node's settings.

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
    /// Edits `twists` as text; returns whether they changed.
    pub fn ui(&mut self, ui: &mut egui::Ui, id: egui::Id, twists: &mut Vec<Twist>) -> bool {
        // Changed elsewhere (the view, undo): show the new twists, unless typing.
        let typing = ui.memory(|m| m.has_focus(id));
        if self.synced.as_ref() != Some(twists) && !typing {
            self.text = format_twists(twists);
            self.synced = Some(twists.clone());
            self.error = None;
        }
        let edit = egui::TextEdit::multiline(&mut self.text)
            .id(id)
            .hint_text("e.g. RU {2}IF2 xw")
            .font(egui::TextStyle::Monospace)
            .desired_rows(2)
            .desired_width(f32::INFINITY);
        let response = ui.add(edit);
        let mut changed = false;
        if response.changed() {
            match parse_sequence(&self.text) {
                Ok(parsed) => {
                    self.error = None;
                    if parsed != *twists {
                        *twists = parsed.clone();
                        changed = true;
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
        changed
    }
}
