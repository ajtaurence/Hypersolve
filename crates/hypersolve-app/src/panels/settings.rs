//! Settings: how the puzzle looks, animates and responds to the mouse. A window, so
//! the puzzle stays usable while trying them out.

use eframe::egui;
use hypersolve_core::Face;

use crate::app::Settings;
use crate::render::geometry::{COLORS, Camera, Projection, Style};
use crate::render::widget::Controls;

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
    let label = ui.label(label);
    if !help.is_empty() {
        label.on_hover_text(help);
    }
    ui.add(widget);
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

pub fn ui(ui: &mut egui::Ui, s: &mut Settings) {
    appearance(ui, &mut s.projection, &mut s.style);
    animation(ui, &mut s.controls);
    mouse(ui, &mut s.controls);
    camera(ui, &mut s.camera);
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
            ui.label(CELL_NAMES[face as usize]);
            ui.color_edit_button_srgba(&mut st.colors[face as usize]);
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
