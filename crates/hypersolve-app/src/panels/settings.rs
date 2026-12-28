//! Settings: how the puzzle looks, animates and responds to the mouse. A window, so
//! the puzzle stays usable while trying them out.

use std::path::Path;
use std::time::Duration;

use eframe::egui;
use hypersolve::FRONTIER_RADIUS;
use hypersolve_core::Face;
use hypersolve_tables::frontier::Frontier;
use hypersolve_tables::h1_ball::H1Ball;

use crate::app::Settings;
use crate::frontier;
use crate::render::geometry::{COLORS, Camera, Projection, Style};
use crate::render::widget::Controls;
use crate::search::{self, Distances, SolverSettings};

/// A titled grid of labeled rows; returns whether its Defaults button was clicked.
fn section(ui: &mut egui::Ui, title: &str, rows: impl FnOnce(&mut egui::Ui)) -> bool {
    ui.add_space(6.0);
    let reset = ui
        .horizontal(|ui| {
            ui.strong(title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.small_button("Defaults").clicked()
            })
            .inner
        })
        .inner;
    egui::Grid::new(title).num_columns(2).show(ui, rows);
    ui.separator();
    reset
}

fn row(ui: &mut egui::Ui, label: &str, help: &str, widget: impl egui::Widget) {
    let mut label = ui.label(label);
    if !help.is_empty() {
        label = label.on_hover_text(help);
    }
    ui.add(widget).labelled_by(label.id);
    ui.end_row();
}

fn slider(value: &mut f32, range: std::ops::RangeInclusive<f32>) -> egui::Slider<'_> {
    egui::Slider::new(value, range)
}

const CELL_NAMES: [&str; 8] = [
    "R (right)",
    "L (left)",
    "U (up)",
    "D (down)",
    "F (front)",
    "B (back)",
    "O (out)",
    "I (in)",
];

/// The window's pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Search,
    View,
}

pub fn ui(ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
    ui.horizontal(|ui| {
        ui.selectable_value(page, Page::Search, "Search");
        ui.selectable_value(page, Page::View, "View");
    });
    ui.separator();
    match page {
        Page::Search => searching(ui, &mut s.solver),
        Page::View => {
            appearance(ui, &mut s.projection, &mut s.style);
            animation(ui, &mut s.controls);
            mouse(ui, &mut s.controls);
            camera(ui, &mut s.camera);
        }
    }
}

/// Size of the solver's tables, without the two-phase search's.
const SOLVER_BYTES: usize = 494_000_000;

/// How fast the search is with a distance table, relative to the default. Measured by
/// `bench_tables`, and `bench_frontier` for the one on disk.
fn speed(d: Distances) -> &'static str {
    match d {
        Distances::Small => "1/30",
        Distances::Medium => "1/2",
        Distances::Large => "1",
        Distances::Disk => "1/2",
    }
}

/// How long building the largest distance table took on a laptop with 8 cores.
const BUILD_TIME: &str = "about 10 minutes";

fn size(bytes: usize) -> String {
    match bytes {
        0..1_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        1_000_000..1_000_000_000 => format!("{:.0} MB", bytes as f64 / 1e6),
        1_000_000_000..10_000_000_000 => format!("{:.1} GB", bytes as f64 / 1e9),
        _ => format!("{:.0} GB", bytes as f64 / 1e9),
    }
}

/// The choice of distance table, in `folder`.
fn distance_tables(ui: &mut egui::Ui, choice: &mut Distances, folder: &Path) {
    ui.label("Distance table").on_hover_text(
        "Tells which states are this close to solved, so the search can stop there. A larger one for the same distance has fewer false hits to check.",
    );
    ui.vertical(|ui| {
        let built = frontier::is_built(folder);
        egui::Grid::new("distance tables")
            .num_columns(3)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                for title in ["Up to", "Size", "Speed"] {
                    ui.weak(title);
                }
                ui.end_row();
                for d in [Distances::Small, Distances::Medium, Distances::Large] {
                    let table = d.table();
                    ui.push_id(size(table.bytes()), |ui| {
                        ui.radio_value(choice, d, format!("{} twists", table.radius()));
                    });
                    ui.label(size(table.bytes()));
                    ui.label(format!("{}×", speed(d)));
                    ui.end_row();
                }
                let r = FRONTIER_RADIUS;
                ui.add_enabled_ui(built, |ui| {
                    ui.radio_value(choice, Distances::Disk, format!("{r} twists"))
                        .on_hover_text(
                            "Read from disk during the search, when ruling out 11 twists or more",
                        )
                        .on_disabled_hover_text("Not built yet");
                });
                let bytes = Frontier::bytes_for(r) as usize;
                ui.add_enabled(built, egui::Label::new(format!("{} on disk", size(bytes))));
                ui.add_enabled(
                    built,
                    egui::Label::new(format!("{}×", speed(Distances::Disk))),
                );
                ui.end_row();
            });
        if !built {
            build_row(ui, folder);
        }
        if frontier::take_built() && built {
            *choice = Distances::Disk;
        }
    });
    ui.end_row();
}

/// Building the table on disk, or how that is going.
fn build_row(ui: &mut egui::Ui, folder: &Path) {
    let state = frontier::peek();
    if let frontier::State::Building { done, stop } = &state {
        ui.horizontal(|ui| {
            let bar = egui::ProgressBar::new(*done as f32).desired_width(150.0);
            ui.add(bar.text(format!("Building, {:.0}%", done * 100.0)));
            let canceling = stop.is_stopped();
            let text = if canceling { "Canceling" } else { "Cancel" };
            if ui
                .add_enabled(!canceling, egui::Button::new(text))
                .clicked()
            {
                stop.stop();
            }
        });
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        return;
    }
    let needed = Frontier::build_space();
    let free = frontier::free_space(folder);
    let fits = free.is_none_or(|f| f >= needed);
    ui.horizontal(|ui| {
        let button = egui::Button::new(format!("Build for {FRONTIER_RADIUS} twists"));
        if ui
            .add_enabled(fits, button)
            .on_hover_text(format!(
                "Uses every CPU thread, and up to {} of disk while building",
                size(needed as usize)
            ))
            .on_disabled_hover_text(format!(
                "Needs {} of free disk space. The tables folder has {}.",
                size(needed as usize),
                size(free.unwrap_or(0) as usize)
            ))
            .clicked()
        {
            frontier::start(folder.to_owned());
        }
        ui.weak(BUILD_TIME);
    });
    if let frontier::State::Failed(e) = &state {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("Could not build the table: {e}"),
        );
    }
}

/// A thread count (or the like) that is automatic unless set.
fn auto(ui: &mut egui::Ui, label: &str, help: &str, value: &mut Option<usize>, max: usize) {
    let mut label = ui.label(label);
    if !help.is_empty() {
        label = label.on_hover_text(help);
    }
    ui.horizontal(|ui| {
        let mut on = value.is_none();
        if ui.checkbox(&mut on, "Auto").changed() {
            *value = (!on).then_some(max);
        }
        if let Some(n) = value {
            ui.add(egui::DragValue::new(n).range(1..=max))
                .labelled_by(label.id);
        }
    });
    ui.end_row();
}

fn searching(ui: &mut egui::Ui, s: &mut SolverSettings) {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let d = SolverSettings::default();
    let reset = section(ui, "Solver", |ui| {
        row(
            ui,
            "Enabled",
            "Finds a path quickly, then shorter ones",
            egui::Checkbox::without_text(&mut s.fast),
        );
        auto(ui, "Threads", "", &mut s.fast_threads, cpus);
        row(
            ui,
            "Two-phase search",
            &format!(
                "Finds paths one to two twists shorter in the first second. Its table is {}.",
                size(H1Ball::table_bytes())
            ),
            egui::Checkbox::without_text(&mut s.two_phase),
        );
        ui.label("Tables");
        let two_phase = if s.two_phase {
            H1Ball::table_bytes()
        } else {
            0
        };
        ui.label(size(SOLVER_BYTES + two_phase));
        ui.end_row();
    });
    if reset {
        (s.fast, s.fast_threads, s.two_phase) = (d.fast, d.fast_threads, d.two_phase);
    }

    let folder = s.folder();
    let reset = section(ui, "Exhaustive lower bound search", |ui| {
        row(
            ui,
            "Enabled",
            "Rules out every path of 1 twist, then 2, and so on. The first one it finds is optimal.",
            egui::Checkbox::without_text(&mut s.optimal),
        );
        auto(ui, "Threads", "", &mut s.optimal_threads, cpus);
        distance_tables(ui, &mut s.distances, &folder);
    });
    if reset {
        (s.optimal, s.optimal_threads, s.distances) = (d.optimal, d.optimal_threads, d.distances);
    }

    let (fast, optimal) = search::loaded_bytes();
    let reset = section(ui, "Tables", |ui| {
        row(
            ui,
            "Keep in memory",
            "Otherwise they are read from disk as needed, which is up to a third slower if there is memory to cache them and much slower if not",
            egui::Checkbox::without_text(&mut s.resident),
        );
        row(
            ui,
            "Load at startup",
            "",
            egui::Checkbox::without_text(&mut s.preload),
        );
        ui.label("Loaded");
        ui.horizontal(|ui| {
            let loaded = fast + optimal;
            ui.label(size(loaded));
            if ui
                .add_enabled(loaded > 0, egui::Button::new("Unload"))
                .clicked()
            {
                search::unload();
            }
        });
        ui.end_row();
        let label = ui.label("Folder");
        let default = SolverSettings::default().folder().display().to_string();
        ui.add(egui::TextEdit::singleline(&mut s.folder).hint_text(default))
            .labelled_by(label.id);
        ui.end_row();
    });
    if reset {
        (s.resident, s.preload) = (d.resident, d.preload);
        s.folder = d.folder;
    }
}

fn appearance(ui: &mut egui::Ui, p: &mut Projection, st: &mut Style) {
    let reset = section(ui, "Projection", |ui| {
        row(
            ui,
            "4D field of view",
            "More makes the I cell smaller and the side cells deeper",
            slider(&mut p.fov_4d, 1.0..=150.0).suffix("°"),
        );
        row(
            ui,
            "3D field of view",
            "0 is orthographic",
            slider(&mut p.fov_3d, 0.0..=120.0).suffix("°"),
        );
        row(ui, "Cell size", "", slider(&mut p.cell_scale, 0.3..=1.0));
        row(
            ui,
            "Sticker size",
            "",
            slider(&mut p.sticker_scale, 0.3..=1.0),
        );
    });
    if reset {
        *p = Projection::default();
    }

    let reset = section(ui, "Colors", |ui| {
        for face in Face::ALL {
            let label = ui.label(CELL_NAMES[face as usize]);
            ui.color_edit_button_srgba(&mut st.colors[face as usize])
                .labelled_by(label.id);
            ui.end_row();
        }
    });
    if reset {
        st.colors = COLORS;
    }

    let reset = section(ui, "Lighting and outlines", |ui| {
        row(
            ui,
            "Ambient light",
            "Brightness of faces turned away from the light",
            slider(&mut st.ambient, 0.0..=1.0),
        );
        row(
            ui,
            "Light direction",
            "Around the vertical",
            slider(&mut st.light_yaw, -180.0..=180.0).suffix("°"),
        );
        row(
            ui,
            "Light elevation",
            "",
            slider(&mut st.light_pitch, -90.0..=90.0).suffix("°"),
        );
        row(
            ui,
            "Outline width",
            "",
            slider(&mut st.outline_width, 0.0..=3.0),
        );
        row(
            ui,
            "Outline opacity",
            "",
            slider(&mut st.outline_opacity, 0.0..=1.0),
        );
    });
    if reset {
        *st = Style {
            colors: st.colors,
            ..Style::default()
        };
    }
}

fn animation(ui: &mut egui::Ui, c: &mut Controls) {
    let reset = section(ui, "Animation", |ui| {
        row(
            ui,
            "Twist duration",
            "Seconds per twist when nothing else is waiting",
            slider(&mut c.twist_seconds, 0.0..=1.0).suffix(" s"),
        );
        row(
            ui,
            "Catch-up",
            "Extra speed per waiting twist, so long sequences finish quickly",
            slider(&mut c.catch_up, 0.0..=2.0),
        );
        row(
            ui,
            "Smooth twists",
            "Ease in and out instead of turning at a steady speed",
            egui::Checkbox::without_text(&mut c.smooth),
        );
    });
    if reset {
        let d = Controls::default();
        (c.twist_seconds, c.catch_up, c.smooth) = (d.twist_seconds, d.catch_up, d.smooth);
    }
}

fn mouse(ui: &mut egui::Ui, c: &mut Controls) {
    let reset = section(ui, "Mouse", |ui| {
        row(
            ui,
            "Left click turns clockwise",
            "As written in notation (RU); otherwise left click turns the other way",
            egui::Checkbox::without_text(&mut c.left_click_clockwise),
        );
        row(
            ui,
            "Gizmo size",
            "As a fraction of the cell",
            slider(&mut c.gizmo_size, 0.3..=1.0),
        );
        row(
            ui,
            "Gizmo opacity",
            "",
            slider(&mut c.gizmo_opacity, 0.0..=1.0),
        );
        row(
            ui,
            "Orbit speed",
            "Camera turn per point dragged",
            slider(&mut c.orbit_speed, 0.05..=2.0).suffix("°"),
        );
        row(
            ui,
            "Zoom speed",
            "",
            slider(&mut c.zoom_speed, 0.0002..=0.01).logarithmic(true),
        );
    });
    if reset {
        *c = Controls {
            twist_seconds: c.twist_seconds,
            catch_up: c.catch_up,
            smooth: c.smooth,
            ..Controls::default()
        };
    }
}

fn camera(ui: &mut egui::Ui, cam: &mut Camera) {
    let reset = section(ui, "Camera", |ui| {
        row(
            ui,
            "Yaw",
            "",
            egui::DragValue::from_get_set(|v| {
                if let Some(v) = v {
                    cam.yaw = (v as f32).to_radians();
                }
                f64::from(cam.yaw.to_degrees())
            })
            .suffix("°"),
        );
        row(ui, "Pitch", "", slider(&mut cam.pitch, -1.5..=1.5));
        row(
            ui,
            "Zoom",
            "",
            slider(&mut cam.zoom, 0.3..=4.0).logarithmic(true),
        );
    });
    if reset {
        *cam = Camera::default();
    }
}
