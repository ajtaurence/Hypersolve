//! Text boxes for things that are kept parsed.

use eframe::egui;
use hypersolve::scramble::Seed;
use hypersolve_core::Twist;
use hypersolve_core::notation::parse_sequence;

use crate::state::format_twists;

/// Something written as text.
pub trait Written: Clone + PartialEq {
    fn read(text: &str) -> Result<Self, String>;
    fn write(&self) -> String;
}

impl Written for Vec<Twist> {
    fn read(text: &str) -> Result<Self, String> {
        parse_sequence(text).map_err(|e| e.to_string())
    }

    fn write(&self) -> String {
        format_twists(self)
    }
}

impl Written for Seed {
    fn read(text: &str) -> Result<Self, String> {
        text.parse()
            .map_err(|e: hypersolve::scramble::ParseSeedError| e.to_string())
    }

    fn write(&self) -> String {
        self.to_string()
    }
}

/// Keeps what is typed while it can't be read, and follows the value otherwise.
#[derive(Debug)]
pub struct TextEditor<T> {
    text: String,
    /// The value `text` was last set from or read as.
    synced: Option<T>,
    error: Option<String>,
}

impl<T> Default for TextEditor<T> {
    fn default() -> Self {
        TextEditor {
            text: String::new(),
            synced: None,
            error: None,
        }
    }
}

impl<T: Written> TextEditor<T> {
    /// Whether the text can't be read, so that the value is something older.
    pub fn is_unreadable(&self) -> bool {
        self.error.is_some()
    }

    /// Edits `value` in a box of `width`; returns whether the box has the keyboard.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        hint: &str,
        width: f32,
        value: &mut T,
    ) -> bool {
        // Changed elsewhere (the view, undo): show the new value, unless typing.
        let typing = ui.memory(|m| m.has_focus(id));
        if self.synced.as_ref() != Some(value) && !typing {
            self.text = value.write();
            self.synced = Some(value.clone());
            self.error = None;
        }
        let edit = egui::TextEdit::singleline(&mut self.text)
            .id(id)
            .hint_text(hint)
            .font(egui::TextStyle::Monospace)
            .desired_width(width);
        let response = ui.add(edit);
        if response.changed() {
            match T::read(&self.text) {
                Ok(read) => {
                    self.error = None;
                    if read != *value {
                        value.clone_from(&read);
                    }
                    self.synced = Some(read);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if response.lost_focus() && self.error.is_none() {
            // Tidy into the display form.
            self.text = value.write();
        }
        response.has_focus()
    }

    /// Says what is wrong with the text, if anything.
    pub fn error(&self, ui: &mut egui::Ui) {
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }
}
