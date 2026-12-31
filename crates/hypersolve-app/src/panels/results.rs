//! The search on the right: its limits, how far apart the ends are, and the paths.

use std::time::Duration;

use eframe::egui::{self, RichText, vec2};
use hypersolve_core::Move;

use crate::app::Settings;
use crate::panels::paths::PathList;
use crate::problem::{Problem, Query};
use crate::search::{self, Limits, Phase, Search, Status};

/// The color of good news.
const GOOD: egui::Color32 = egui::Color32::from_rgb(80, 200, 120);

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Find,
    Stop,
    /// Show this path.
    Pick(Vec<Move>),
}

pub fn ui(
    ui: &mut egui::Ui,
    problem: &Problem,
    // What to search, or why it can't be.
    query: Result<Query, String>,
    settings: &mut Settings,
    search: Option<&Search>,
    picked: Option<&[Move]>,
    list: &mut PathList,
) -> Option<Action> {
    let mut action = None;
    let status = search.map(Search::status);
    let running = status.as_ref().is_some_and(Status::is_running);
    ui.add_space(6.0);
    ui.vertical_centered_justified(|ui| {
        let selection = ui.visuals().selection;
        let button = |text: &str| {
            let text = RichText::new(text)
                .strong()
                .size(15.0)
                .color(selection.stroke.color);
            egui::Button::new(text)
                .fill(selection.bg_fill)
                .min_size(vec2(0.0, 34.0))
        };
        if running {
            if ui.add(button("Stop")).clicked() {
                action = Some(Action::Stop);
            }
        } else if ui
            .add_enabled(query.is_ok(), button("Find paths"))
            .on_hover_text("Ctrl+Enter")
            .clicked()
        {
            action = Some(Action::Find);
        }
    });
    let ready = query.is_ok();
    let mut met = false;
    match query {
        // Known without a search, which can still find longer ways.
        Ok(query) if query.is_met() => {
            met = true;
            ui.colored_label(
                GOOD,
                if query.is_open() {
                    "From and To already match"
                } else {
                    "From and To are the same state"
                },
            );
        }
        Ok(_) => {}
        Err(e) => {
            ui.colored_label(ui.visuals().warn_fg_color, e);
        }
    }
    if ready && problem.from.open_start().is_some() {
        ui.weak(if problem.to.open_start().is_some() {
            "Each path shows one way to fill in From's blanks, pale, that ends up looking like \
             To. Others may not."
        } else {
            "Each path shows one way to fill in From's blanks, pale. Whatever they really are, \
             its twists bring the painted stickers to the same places."
        });
    }
    if let Some(e) = search::not_saved(&settings.solver) {
        ui.colored_label(ui.visuals().warn_fg_color, e);
    }
    ui.add_space(4.0);
    // Lines above come and go, and egui would take the fields for others then, which ends
    // typing in them.
    let fixed = egui::UiBuilder::new().scope_id(egui::Id::unique("limits"));
    ui.scope_builder(fixed, |ui| limit_rows(ui, &mut settings.limits));
    if met && settings.limits.wanted == 1 {
        ui.weak("Raise the number of paths to find ways to come back to it.");
    }
    ui.separator();

    let Some(status) = status else {
        ui.weak("Paths between the two states show up here.");
        return action;
    };
    if running {
        // Keep the clock going.
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    // Results for what was last read would look like results for what is typed.
    if !ready {
        return action;
    }
    if let Some(search) = search {
        summary(ui, &status, &search.limits);
    }
    ui.add_space(6.0);
    let shown = picked.or(status.paths.first().map(Vec::as_slice));
    // The fast solver leaves longer ones on its way, which weren't asked for.
    let wanted = search.map_or(usize::MAX, |s| s.limits.wanted);
    let (paths, more) = status.paths.split_at(status.paths.len().min(wanted));
    // One being played stays, though shorter ones were found since.
    let kept = more.iter().find(|m| shown == Some(m));
    let paths: Vec<Vec<Move>> = paths.iter().chain(kept).cloned().collect();
    let picked = list.ui(ui, problem, &paths, shown);
    action.or(picked.map(Action::Pick))
}

fn limit_rows(ui: &mut egui::Ui, limits: &mut Limits) {
    egui::Grid::new("limits").num_columns(2).show(ui, |ui| {
        let label = ui.label("Shortest paths to find").on_hover_text(
            "1 stops once a path is proven optimal. More goes on to the next shortest.",
        );
        ui.add(egui::DragValue::new(&mut limits.wanted).range(1..=1000))
            .labelled_by(label.id);
        ui.end_row();
        let mut on = limits.length.is_some();
        let label = ui.checkbox(&mut on, "Limit path length");
        if label.changed() {
            limits.length = on.then_some(12);
        }
        if let Some(n) = &mut limits.length {
            ui.add(egui::DragValue::new(n).range(0..=40).suffix(" twists"))
                .labelled_by(label.id);
        }
        ui.end_row();
        let mut on = limits.time.is_some();
        let label = ui.checkbox(&mut on, "Limit search time");
        if label.changed() {
            limits.time = on.then_some(30.0);
        }
        if let Some(t) = &mut limits.time {
            ui.add(egui::DragValue::new(t).range(0.1..=86400.0).suffix(" s"))
                .labelled_by(label.id);
        }
        ui.end_row();
    });
}

/// How far apart the ends are, and what the search is doing or why it ended.
fn summary(ui: &mut egui::Ui, status: &Status, limits: &Limits) {
    let distance = status.distance().unwrap_or_else(|| "unknown".to_owned());
    ui.horizontal(|ui| {
        ui.label("Distance");
        ui.label(RichText::new(distance).strong().size(20.0))
            .on_hover_text("Twists in the shortest path, not counting whole-puzzle rotations");
    });
    if let Some(text) = proof(status) {
        ui.colored_label(GOOD, text);
    }
    if let Some(text) = progress(status, limits) {
        ui.weak(text);
    }
    for phase in [&status.fast, &status.optimal] {
        if let Phase::Failed(e) = phase {
            ui.colored_label(ui.visuals().error_fg_color, e);
            if status.fast == status.optimal {
                break;
            }
        }
    }
    if status.fast == Phase::Off && status.optimal == Phase::Off {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Both searches are off. Turn one on in Settings.",
        );
    }
}

fn seconds(t: Duration) -> String {
    match t.as_secs_f32() {
        s if s < 0.1 => "under 0.1 s".to_owned(),
        s => format!("{s:.1} s"),
    }
}

/// The good news, once the shortest path is known.
fn proof(status: &Status) -> Option<String> {
    let after = status.proven_after.filter(|_| status.is_exact())?;
    // Being the same state is said already.
    (status.upper() != Some(0)).then(|| format!("Optimal path found in {}", seconds(after)))
}

/// What the search is doing, or why it ended if that needs saying.
fn progress(status: &Status, limits: &Limits) -> Option<String> {
    let secs = seconds(status.elapsed());
    let exact = status.is_exact();
    // The fast solver's path can be known to be a shortest too, such as an empty one.
    let (found, wanted) = (status.proven.max(usize::from(exact)), limits.wanted);
    if status.is_loading() {
        return Some(search::loading().unwrap_or_else(|| "Loading tables".to_owned()));
    }
    if status.is_running() {
        return Some(if exact && wanted > 1 {
            format!("Finding more: {found} of {wanted}, {secs}")
        } else {
            format!("Searching, {secs}")
        });
    }
    if status.complete {
        return match limits.length {
            Some(n) if status.paths.is_empty() => {
                Some(format!("No path of {n} twists or fewer exists"))
            }
            Some(n) if found < wanted && wanted > 1 => {
                Some(format!("Only {found} within {n} twists"))
            }
            _ if wanted > 1 => Some(format!("{found} shortest found in {secs}")),
            _ => None,
        };
    }
    if [&status.fast, &status.optimal]
        .iter()
        .all(|p| matches!(p, Phase::Failed(_) | Phase::Off))
    {
        return None;
    }
    // The lower bound search has more to say, unless it isn't running.
    let exhausted = status.exhausted && matches!(status.optimal, Phase::Off | Phase::Failed(_));
    if let (true, true, Some(n)) = (exhausted, status.paths.is_empty(), limits.length) {
        return Some(format!("No path of {n} twists or fewer found"));
    }
    let why = if status.stopped {
        format!("Stopped after {secs}")
    } else if exhausted {
        format!("Search finished ({secs})")
    } else {
        format!("Time limit reached ({secs})")
    };
    Some(if exact && found < wanted && status.optimal == Phase::Off {
        format!("{why} with {found} of {wanted} paths. Only the exhaustive search finds more.")
    } else if exact {
        format!("{why} with {found} of {wanted} paths")
    } else if status.paths.is_empty() {
        format!("{why}. No path found.")
    } else {
        format!("{why}. There may be a shorter path.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn says_why_it_ended() {
        let m: Vec<Move> = Move::all().take(3).collect();
        let mut limits = Limits::default();
        let mut s = Status::default();
        s.fast = Phase::Done;
        s.optimal = Phase::Done;
        s.lower = 2;
        s.paths.push(m);
        assert_eq!(proof(&s), None);
        let text = progress(&s, &limits).unwrap();
        assert!(text.starts_with("Time limit reached") && text.ends_with("shorter path."));

        // Proven: that is what counts, not the time.
        s.lower = 3;
        s.proven_after = Some(Duration::from_millis(1200));
        s.complete = true;
        assert_eq!(proof(&s).unwrap(), "Optimal path found in 1.2 s");
        assert_eq!(progress(&s, &limits), None);

        // Proven, but more were wanted.
        limits.wanted = 10;
        s.complete = false;
        s.proven = 4;
        assert!(proof(&s).is_some());
        let text = progress(&s, &limits).unwrap();
        assert!(text.ends_with("with 4 of 10 paths"), "{text}");

        // The solver alone ran out of paths, which isn't a proof.
        let mut alone = Status::default();
        (alone.fast, alone.exhausted) = (Phase::Done, true);
        let limited = Limits {
            length: Some(5),
            ..Limits::default()
        };
        assert_eq!(
            progress(&alone, &limited).unwrap(),
            "No path of 5 twists or fewer found"
        );

        // Nothing to do, and no search for more.
        let mut met = Status::default();
        (met.fast, met.exhausted) = (Phase::Done, true);
        met.paths.push(Vec::new());
        let text = progress(&met, &limits).unwrap();
        assert!(text.contains("1 of 10 paths. Only"), "{text}");

        // Ruled out.
        limits.length = Some(5);
        s.paths.clear();
        (s.proven, s.proven_after, s.lower, s.complete) = (0, None, 6, true);
        assert_eq!(proof(&s), None);
        assert_eq!(
            progress(&s, &limits).unwrap(),
            "No path of 5 twists or fewer exists"
        );
    }
}
