//! Settings: how the puzzle looks, animates and responds to the mouse. A window, so
//! the puzzle stays usable while trying them out.

use eframe::egui;
use hypersolve::BALL_RADII;
use hypersolve_core::Face;
use hypersolve_tables::class_ball::ClassBall;

use crate::app::Settings;
use crate::render::geometry::{COLORS, Camera, Projection, Style};
use crate::render::widget::Controls;
use crate::search::{self, SolverSettings};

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

/// Sizes of the solver's tables, and of the lower bound search's besides the
/// distance table.
const SOLVER_BYTES: usize = 494_000_000;
const BOUND_BYTES: usize = 278_000_000;

/// How fast the search is with a distance table, relative to the default (6).
/// Measured by `bench_tables`; 7 is an extrapolation.
fn speed(radius: u8) -> &'static str {
    match radius {
        4 => "1/70",
        5 => "1/17",
        6 => "1",
        _ => "about 10",
    }
}

fn size(bytes: usize) -> String {
    match bytes {
        0..1_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        1_000_000..1_000_000_000 => format!("{:.0} MB", bytes as f64 / 1e6),
        1_000_000_000..10_000_000_000 => format!("{:.1} GB", bytes as f64 / 1e9),
        _ => format!("{:.0} GB", bytes as f64 / 1e9),
    }
}

/// Memory for building a table: the largest needs the layer before its last as well.
fn needed(radius: u8) -> u64 {
    ClassBall::bytes_for(radius) as u64 * 11 / 10
}

fn distance_tables(ui: &mut egui::Ui, radius: &mut u8) {
    ui.label("Distance table").on_hover_text(
        "Holds the distance of every state this close to solved. The search ends where the table begins.",
    );
    egui::Grid::new("distance tables")
        .num_columns(3)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for title in ["Up to", "Size", "Speed"] {
                ui.weak(title);
            }
            ui.end_row();
            for r in BALL_RADII {
                let memory = search::memory();
                let fits = memory == 0 || needed(r) < memory;
                let bytes = ClassBall::bytes_for(r);
                ui.add_enabled_ui(fits, |ui| {
                    ui.radio_value(radius, r, format!("{r} twists"))
                        .on_disabled_hover_text(format!(
                            "Needs about {} of memory. This computer has {}.",
                            size(needed(r) as usize),
                            size(memory as usize)
                        ));
                });
                let estimate = if r == 7 { "about " } else { "" };
                ui.add_enabled(fits, egui::Label::new(format!("{estimate}{}", size(bytes))));
                ui.add_enabled(fits, egui::Label::new(format!("{}×", speed(r))));
                ui.end_row();
            }
        });
    ui.end_row();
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
        auto(
            ui,
            "Symmetries",
            "How many rotated, mirrored or inverted versions of the problem to search at once",
            &mut s.images,
            48,
        );
        ui.label("Tables");
        ui.label(size(SOLVER_BYTES));
        ui.end_row();
    });
    if reset {
        (s.fast, s.fast_threads, s.images) = (d.fast, d.fast_threads, d.images);
    }

    let reset = section(ui, "Exhaustive lower bound search", |ui| {
        row(
            ui,
            "Enabled",
            "Rules out every path of 1 twist, then 2, and so on. The first one it finds is optimal.",
            egui::Checkbox::without_text(&mut s.optimal),
        );
        auto(ui, "Threads", "", &mut s.optimal_threads, cpus);
        distance_tables(ui, &mut s.ball_radius);
        ui.label("Other tables");
        ui.label(size(BOUND_BYTES));
        ui.end_row();
    });
    if reset {
        (s.optimal, s.optimal_threads, s.ball_radius) =
            (d.optimal, d.optimal_threads, d.ball_radius);
    }

    let (fast, optimal) = search::loaded_bytes();
    let reset = section(ui, "Tables", |ui| {
        row(
            ui,
            "Keep in memory",
            "Otherwise they are read from disk as needed, which is up to 5% slower if there is memory to cache them and much slower if not",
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
