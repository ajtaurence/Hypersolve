//! The paths found, grouped by length and written out in full.

use std::collections::HashMap;

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Color32, FontId, Rect, Role, Sense, TextStyle, WidgetInfo, vec2};
use hypersolve_core::Move;

use crate::problem::Problem;
use crate::state::format_twists;

/// Space around a path's text.
const MARGIN: egui::Vec2 = vec2(6.0, 3.0);

/// The list as it was last laid out. There can be a thousand paths, so they are only
/// written and measured again when something changed.
#[derive(Debug, Default)]
pub struct PathList {
    problem: Problem,
    written: Written,
    paths: Vec<Vec<Move>>,
    lines: Vec<Line>,
    /// What the heights were measured for.
    measured: Option<(f32, FontId, f32)>,
    /// Where each line starts, and the end.
    tops: Vec<f32>,
}

#[derive(Debug)]
enum Line {
    /// Above the paths of one length.
    Heading(String),
    Path {
        /// Which of the paths.
        index: usize,
        twists: String,
        /// Whole-puzzle rotations at the end, which don't count as twists.
        rotation: String,
    },
}

impl Line {
    fn job(&self, font: &FontId, width: f32, color: Color32, weak: Color32) -> LayoutJob {
        let mut job = LayoutJob {
            wrap: TextWrapping::wrap_at_width(width),
            ..LayoutJob::default()
        };
        let mut add = |text: &str, color| {
            job.append(text, 0.0, TextFormat::simple(font.clone(), color));
        };
        match self {
            Line::Heading(text) => add(text, color),
            Line::Path {
                twists, rotation, ..
            } => {
                add(twists, color);
                if !rotation.is_empty() {
                    add(if twists.is_empty() { "" } else { " " }, weak);
                    add(rotation, weak);
                }
            }
        }
        job
    }

    fn text(&self) -> String {
        match self {
            Line::Heading(text) => text.clone(),
            Line::Path {
                twists, rotation, ..
            } => format!("{twists} {rotation}").trim().to_owned(),
        }
    }
}

/// The twists and last rotation of paths written out already.
type Written = HashMap<Vec<Move>, (String, String)>;

/// `paths` (shortest first) under a heading for each length.
fn lines(problem: &Problem, paths: &[Vec<Move>], written: &mut Written) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut index = 0;
    for group in paths.chunk_by(|a, b| a.len() == b.len()) {
        let n = group[0].len();
        let mut heading = format!("{n} twist{}", if n == 1 { "" } else { "s" });
        if group.len() > 1 {
            heading += &format!(", {} paths", group.len());
        }
        lines.push(Line::Heading(heading));
        for m in group {
            let write = || match problem.path(m) {
                Ok(path) => {
                    let end = path.iter().rposition(|t| !t.is_rotation());
                    let (twists, rotation) = path.split_at(end.map_or(0, |i| i + 1));
                    (format_twists(twists), format_twists(rotation))
                }
                Err(e) => (e, String::new()),
            };
            let (twists, rotation) = written.entry(m.clone()).or_insert_with(write).clone();
            let nothing = twists.is_empty() && rotation.is_empty();
            lines.push(Line::Path {
                index,
                twists: if nothing {
                    "Nothing to do".to_owned()
                } else {
                    twists
                },
                rotation,
            });
            index += 1;
        }
    }
    lines
}

impl PathList {
    /// Lists `paths`, `shown` being the one in the view. Returns one that was clicked.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        problem: &Problem,
        paths: &[Vec<Move>],
        shown: Option<&[Move]>,
    ) -> Option<Vec<Move>> {
        if self.paths != paths || self.problem != *problem {
            if self.problem != *problem {
                self.problem = problem.clone();
                self.written.clear();
            }
            self.paths = paths.to_vec();
            self.lines = lines(problem, paths, &mut self.written);
            self.measured = None;
        }
        if paths.len() > 1 {
            ui.horizontal(|ui| {
                ui.weak("Click a path to play it");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Copy all").clicked() {
                        ui.ctx().copy_text(self.text());
                    }
                });
            });
        }
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                clicked = self.lines_ui(ui, viewport, shown);
            });
        clicked
    }

    /// Every path, one on each line.
    fn text(&self) -> String {
        let paths = self.lines.iter().filter(|l| matches!(l, Line::Path { .. }));
        paths.map(Line::text).collect::<Vec<_>>().join("\n")
    }

    fn lines_ui(
        &mut self,
        ui: &mut egui::Ui,
        viewport: Rect,
        shown: Option<&[Move]>,
    ) -> Option<Vec<Move>> {
        let font = TextStyle::Monospace.resolve(ui.style());
        let heading = TextStyle::Body.resolve(ui.style());
        let font_of = |line: &Line| match line {
            Line::Heading(_) => heading.clone(),
            Line::Path { .. } => font.clone(),
        };
        let width = ui.available_width();
        let wrap = width - 2.0 * MARGIN.x;
        let measured = Some((width, font.clone(), ui.ctx().pixels_per_point()));
        if self.measured != measured {
            self.measured = measured;
            self.tops = vec![0.0];
            for (i, line) in self.lines.iter().enumerate() {
                let job = line.job(&font_of(line), wrap, Color32::WHITE, Color32::WHITE);
                let text = ui.fonts_mut(|f| f.layout_job(job)).size().y;
                // Set each length apart from the one before.
                let gap = if matches!(line, Line::Heading(_)) && i > 0 {
                    6.0
                } else {
                    0.0
                };
                self.tops.push(self.tops[i] + gap + text + 2.0 * MARGIN.y);
            }
        }
        ui.set_width(width);
        ui.set_height(self.tops[self.lines.len()]);
        let origin = ui.min_rect().min;
        let first = self.tops.partition_point(|&y| y <= viewport.min.y).max(1) - 1;
        // A heading and a path more at either end, for the keyboard to move on to.
        let last = self.tops.partition_point(|&y| y <= viewport.max.y) + 2;
        let first = first.saturating_sub(2);
        let mut clicked = None;
        for (i, line) in self.lines.iter().enumerate().take(last).skip(first) {
            let rect = Rect::from_min_max(
                origin + vec2(0.0, self.tops[i]),
                origin + vec2(width, self.tops[i + 1]),
            );
            let v = ui.visuals();
            let (mut color, mut weak) = (v.text_color(), v.weak_text_color());
            let mut fill = None;
            // Lines move as paths are found, and a click must not land on another path.
            let id = match line {
                Line::Heading(text) => ui.scope_id().with(text),
                Line::Path { index, .. } => ui.scope_id().with(&self.paths[*index]),
            };
            let sense = match line {
                Line::Heading(_) => Sense::hover(),
                Line::Path { .. } => Sense::click(),
            };
            let response = ui.interact(rect, id, sense);
            match line {
                Line::Heading(text) => {
                    color = weak;
                    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
                }
                Line::Path { index, .. } => {
                    let path = &self.paths[*index];
                    let on = shown == Some(path);
                    response
                        .widget_info(|| WidgetInfo::selected(Role::Button, true, on, line.text()));
                    if on {
                        fill = Some(v.selection.bg_fill);
                        color = v.selection.stroke.color;
                        weak = color.gamma_multiply(0.7);
                    } else if response.hovered() || response.has_focus() {
                        fill = Some(v.widgets.hovered.weak_bg_fill);
                    }
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        clicked = Some(path.clone());
                    }
                }
            }
            if let Some(fill) = fill {
                ui.painter().rect_filled(rect, 4.0, fill);
            }
            let galley =
                ui.fonts_mut(|f| f.layout_job(line.job(&font_of(line), wrap, color, weak)));
            let at = egui::pos2(
                rect.min.x + MARGIN.x,
                rect.max.y - MARGIN.y - galley.size().y,
            );
            ui.painter().galley(at, galley, color);
        }
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::notation::parse_sequence;

    #[test]
    fn paths_are_grouped_and_written_in_full() {
        let mut problem = Problem::default();
        problem.to.twists = parse_sequence("RU xy").unwrap();
        let paths: Vec<Vec<Move>> = [vec![0], vec![1, 30], vec![2, 40]]
            .map(|p: Vec<u8>| p.into_iter().map(|i| Move::new(i).unwrap()).collect())
            .into();
        let list = PathList {
            lines: lines(&problem, &paths, &mut Written::new()),
            ..PathList::default()
        };
        let headings = list.lines.iter().filter_map(|l| match l {
            Line::Heading(text) => Some(text.as_str()),
            Line::Path { .. } => None,
        });
        assert_eq!(
            headings.collect::<Vec<_>>(),
            ["1 twist", "2 twists, 2 paths"]
        );
        // What is copied is the whole path, rotation and all.
        for (text, m) in list.text().lines().zip(&paths) {
            assert_eq!(text, format_twists(&problem.path(m).unwrap()));
        }
        assert_eq!(list.text().lines().count(), 3);
        let lines = lines(&Problem::default(), &[Vec::new()], &mut Written::new());
        let texts: Vec<String> = lines.iter().map(Line::text).collect();
        assert_eq!(texts, ["0 twists", "Nothing to do"]);
    }
}
