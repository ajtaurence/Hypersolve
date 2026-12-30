//! The timeline bar under the puzzle: the start, then every twist, on one line with a
//! caret like a text field's.
//!
//! - The caret sits after the twists in effect; later twists (which can be redone)
//!   are dimmed.
//! - Click or drag along the line to jump the puzzle there.
//! - Shift-click or Shift-drag selects a stretch of twists, for copying.
//! - Transport buttons and keys step, jump to the ends, and play.
//! - For an end of the problem, the twists can be edited: Backspace and Delete remove
//!   twists (or the selection), and the view's twists go in at the caret.

use std::ops::Range;

use eframe::egui::{self, Color32, FontId, Rect, Sense, Stroke, pos2, vec2};

use crate::state::{Session, count_twists, format_twists};

#[derive(Debug, Default)]
pub struct Timeline {
    /// Playing forward, one twist each time the view is idle.
    pub playing: bool,
    /// Selected twists, as a range of indices into the timeline.
    selection: Option<Range<usize>>,
    /// Whether the twists can be edited (else only played).
    pub editable: bool,
    /// Where a Shift-selection started (a caret position).
    anchor: usize,
    /// Whether the current drag selects rather than moves the caret.
    selecting: bool,
    /// The caret and timeline length last frame, to scroll to the caret when it
    /// moves and to drop a selection when the timeline changes.
    last: (usize, usize),
}

const GAP: f32 = 10.0;
const PAD: f32 = 6.0;

impl Timeline {
    /// The selected twists' text, if any are selected.
    pub fn selection_text(&self, session: &Session) -> Option<String> {
        let r = self.selection.clone().filter(|r| !r.is_empty())?;
        Some(format_twists(session.timeline().get(r)?))
    }

    pub fn select_all(&mut self, session: &Session) {
        self.selection = Some(0..session.timeline().len());
    }

    /// Deletes the selected twists; returns whether any were selected.
    pub fn delete_selection(&mut self, session: &mut Session) -> bool {
        match self.selection.take().filter(|r| !r.is_empty()) {
            Some(r) => {
                session.delete_range(r);
                true
            }
            None => false,
        }
    }

    /// Plays from the caret, or from the start if the caret is at the end.
    pub fn toggle_play(&mut self, session: &mut Session) {
        if self.playing {
            self.playing = false;
        } else if !session.timeline().is_empty() {
            if !session.can_step_forward() {
                session.jump(0);
            }
            self.playing = true;
        }
    }

    /// Steps playback once the view has caught up.
    pub fn tick(&mut self, ctx: &egui::Context, session: &mut Session, view_idle: bool) {
        if !self.playing {
            return;
        }
        if view_idle {
            if session.can_step_forward() {
                session.step_forward();
            } else {
                self.playing = false;
            }
        }
        ctx.request_repaint();
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        self.drop_stale_selection(session);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            self.transport(ui, session);
            ui.separator();
            ui.label(format!(
                "{} / {}",
                count_twists(session.twists()),
                count_twists(session.timeline())
            ))
            .on_hover_text("Not counting whole-puzzle rotations");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.copy_menu(ui, session);
                if self.editable {
                    let redo = ui
                        .add_enabled(session.can_redo(), egui::Button::new("Redo"))
                        .on_hover_text("Ctrl+Shift+Z");
                    if redo.clicked() {
                        session.redo();
                    }
                    let undo = ui
                        .add_enabled(session.can_undo(), egui::Button::new("Undo"))
                        .on_hover_text("Ctrl+Z");
                    if undo.clicked() {
                        session.undo();
                    }
                }
            });
        });
        // The buttons may have changed the twists.
        self.drop_stale_selection(session);
        egui::ScrollArea::horizontal()
            .scroll_source(
                egui::scroll_area::ScrollSource::SCROLL_BAR
                    | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
            )
            .auto_shrink([false, true])
            .show(ui, |ui| self.line(ui, session));
        self.last.0 = session.cursor();
    }

    /// Drops the selection when the timeline has changed since it was last looked at.
    fn drop_stale_selection(&mut self, session: &Session) {
        let len = session.timeline().len();
        if len != self.last.1 {
            self.selection = None;
            self.last.1 = len;
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        let button = |ui: &mut egui::Ui, enabled: bool, icon: &str, help: &str| {
            ui.add_enabled(enabled, egui::Button::new(icon).min_size(vec2(26.0, 0.0)))
                .on_hover_text(help)
                .clicked()
        };
        let (back, fwd) = (session.can_step_back(), session.can_step_forward());
        if button(ui, back, "⏮", "Start (Home)") {
            self.playing = false;
            session.jump(0);
        }
        if button(ui, back, "⏴", "Back (←)") {
            self.playing = false;
            session.step_back();
        }
        let (icon, help) = if self.playing {
            ("⏸", "Pause (Space)")
        } else {
            ("▶", "Play (Space)")
        };
        if button(ui, !session.timeline().is_empty(), icon, help) {
            self.toggle_play(session);
        }
        if button(ui, fwd, "⏵", "Forward (→)") {
            self.playing = false;
            session.step_forward();
        }
        if button(ui, fwd, "⏭", "End (End)") {
            self.playing = false;
            session.jump(session.timeline().len());
        }
    }

    fn copy_menu(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        ui.menu_button("Edit ⏷", |ui| self.copy_items(ui, session));
    }

    /// The copy (and other) actions, shared by the Copy menu and the right-click menu.
    fn copy_items(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        let all = session.timeline();
        let cursor = session.cursor();
        let copy = |ui: &mut egui::Ui, label: &str, text: Option<String>| {
            if ui
                .add_enabled(text.is_some(), egui::Button::new(label))
                .clicked()
            {
                ui.ctx().copy_text(text.unwrap_or_default());
                ui.close();
            }
        };
        let nonempty = |s: &[hypersolve_core::Twist]| (!s.is_empty()).then(|| format_twists(s));
        copy(ui, "Selection (Ctrl+C)", self.selection_text(session));
        copy(ui, "Up to the caret", nonempty(&all[..cursor]));
        copy(ui, "After the caret", nonempty(&all[cursor..]));
        copy(ui, "Everything", nonempty(all));
        ui.separator();
        if ui
            .add_enabled(!all.is_empty(), egui::Button::new("Select all"))
            .clicked()
        {
            self.select_all(session);
            ui.close();
        }
        if !self.editable {
            return;
        }
        ui.separator();
        let selected = self.selection.as_ref().is_some_and(|r| !r.is_empty());
        if ui
            .add_enabled(selected, egui::Button::new("Delete selection (Delete)"))
            .clicked()
        {
            self.delete_selection(session);
            ui.close();
        }
        let len = session.timeline().len();
        if ui
            .add_enabled(
                session.can_step_forward(),
                egui::Button::new("Delete after the caret"),
            )
            .clicked()
        {
            session.delete_range(session.cursor()..len);
            ui.close();
        }
        if ui
            .add_enabled(session.can_undo(), egui::Button::new("Undo edit (Ctrl+Z)"))
            .clicked()
        {
            session.undo();
            ui.close();
        }
        if ui
            .add_enabled(
                session.can_redo(),
                egui::Button::new("Redo edit (Ctrl+Shift+Z)"),
            )
            .clicked()
        {
            session.redo();
            ui.close();
        }
    }

    /// The line of tokens, with its caret, selection and pointer handling.
    fn line(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        let font = FontId::monospace(14.0);
        let visuals = ui.visuals().clone();
        let start = short(session.start_label());
        let painter = ui.painter().clone();
        let galley = |text: String, color| painter.layout_no_wrap(text, font.clone(), color);
        let start = galley(start, visuals.strong_text_color());
        let twists: Vec<_> = session
            .timeline()
            .iter()
            .map(|t| format_twists(&[*t]))
            .collect();
        let galleys: Vec<_> = twists
            .into_iter()
            .map(|s| galley(s, visuals.text_color()))
            .collect();

        // Token extents along x, from the line's left edge.
        let start_w = start.size().x;
        let mut x = PAD + start_w + GAP;
        let spans: Vec<(f32, f32)> = galleys
            .iter()
            .map(|g| {
                let span = (x, x + g.size().x);
                x = span.1 + GAP;
                span
            })
            .collect();
        let height = font.size + 2.0 * PAD;
        let width = (x + PAD).max(ui.available_width());
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
        let left = rect.left();
        // The caret position `k` lies just after token `k` (token 0 is the start).
        let caret_x = |k: usize| {
            left + if k == 0 {
                PAD + start_w + GAP / 2.0
            } else {
                spans[k - 1].1 + GAP / 2.0
            }
        };
        let caret_at = |px: f32| {
            spans
                .iter()
                .take_while(|(a, b)| left + (a + b) / 2.0 < px)
                .count()
        };

        // Pointer: drag or click to move the caret; with Shift, select.
        if response.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
            self.selecting = ui.input(|i| i.modifiers.shift);
            if self.selecting {
                if self.selection.is_none() {
                    self.anchor = session.cursor();
                }
            } else {
                self.selection = None;
            }
            self.playing = false;
        }
        let primary = ui.input(|i| i.pointer.primary_down());
        if ((response.is_pointer_button_down_on() && primary) || response.clicked())
            && let Some(p) = response.interact_pointer_pos()
        {
            let k = caret_at(p.x);
            if self.selecting {
                self.selection = Some(self.anchor.min(k)..self.anchor.max(k));
            } else if k != session.cursor() {
                session.jump(k);
            }
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }

        // Drawing.
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, visuals.extreme_bg_color);
        if let Some(r) = self.selection.clone().filter(|r| !r.is_empty()) {
            let sel = Rect::from_x_y_ranges(caret_x(r.start)..=caret_x(r.end), rect.y_range())
                .shrink2(vec2(0.0, 2.0));
            painter.rect_filled(sel, 3.0, visuals.selection.bg_fill.gamma_multiply(0.6));
        }
        let mid = rect.center().y;
        painter.galley(
            pos2(left + PAD, mid - start.size().y / 2.0),
            start,
            Color32::PLACEHOLDER,
        );
        let cursor = session.cursor();
        for (i, (g, (a, _))) in galleys.into_iter().zip(&spans).enumerate() {
            let color = if i < cursor {
                visuals.text_color()
            } else {
                visuals.weak_text_color()
            };
            painter.galley_with_override_text_color(
                pos2(left + a, mid - g.size().y / 2.0),
                g,
                color,
            );
        }
        if let Some(p) = response.hover_pos().filter(|_| !response.dragged()) {
            let x = caret_x(caret_at(p.x));
            painter.line_segment(
                [pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)],
                Stroke::new(1.0, visuals.weak_text_color()),
            );
        }
        let x = caret_x(cursor);
        painter.line_segment(
            [pos2(x, rect.top() + 2.0), pos2(x, rect.bottom() - 2.0)],
            Stroke::new(2.0, visuals.selection.stroke.color),
        );
        if cursor != self.last.0 {
            let caret = Rect::from_center_size(pos2(x, mid), vec2(80.0, height));
            ui.scroll_to_rect(caret, None);
        }
        // Last, since it may change the twists.
        response.context_menu(|ui| self.copy_items(ui, session));
    }
}

/// The first and last few characters of a long string.
fn short(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 24 {
        s.to_owned()
    } else {
        let (head, tail): (String, String) = (
            chars[..16].iter().collect(),
            chars[chars.len() - 4..].iter().collect(),
        );
        format!("{head}…{tail}")
    }
}
