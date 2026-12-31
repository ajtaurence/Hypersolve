//! Renders views to SVG files without a window, to look at changes to the renderer:
//! `cargo test -p hypersolve-app snapshot -- --ignored` writes them to
//! `target/render-snapshots/`.

use std::fmt::Write;

use eframe::egui::{Pos2, Rect, vec2};
use hypersolve_core::Layer;
use hypersolve_core::oracle::Oracle;
use hypersolve_core::twist::cell_twists;
use hypersolve_core::{Face, Twist};

use super::geometry::{Camera, Motion, Projection, Projector, Style, project};

/// The view as an SVG document.
pub fn svg(
    oracle: &Oracle,
    motion: Option<Motion>,
    camera: &Camera,
    proj: &Projection,
    size: f32,
) -> String {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(size, size));
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\">\
         <rect width=\"100%\" height=\"100%\" fill=\"#1b1b1b\"/>"
    );
    let projector = Projector::new(camera, proj, rect);
    for q in project(oracle, motion, &projector, &Style::default(), None) {
        let points: Vec<String> = q
            .points
            .iter()
            .map(|p| format!("{:.1},{:.1}", p.x, p.y))
            .collect();
        write!(
            out,
            "<polygon points=\"{}\" fill=\"#{:02x}{:02x}{:02x}\" stroke=\"#000\" stroke-opacity=\"0.55\"/>",
            points.join(" "),
            q.fill.r(),
            q.fill.g(),
            q.fill.b()
        )
        .unwrap();
    }
    out + "</svg>"
}

/// The view with the gizmo of `cell` drawn over it, its `hovered` face stronger.
fn svg_with_gizmo(cell: Face, hovered: usize, size: f32) -> String {
    let (camera, proj) = (Camera::default(), Projection::default());
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(size, size));
    let projector = Projector::new(&camera, &proj, rect);
    let mut out = svg(&Oracle::SOLVED, None, &camera, &proj, size);
    out.truncate(out.len() - "</svg>".len());
    for (i, e) in super::gizmo::elements(cell, &projector, proj.cell_scale, 0.85)
        .iter()
        .enumerate()
    {
        let points: Vec<String> = e
            .points
            .iter()
            .map(|p| format!("{:.1},{:.1}", p.x, p.y))
            .collect();
        let opacity = if i == hovered { 0.6 } else { 0.25 };
        write!(
            out,
            "<polygon points=\"{}\" fill=\"#fff\" fill-opacity=\"{opacity}\" stroke=\"#fff\" stroke-opacity=\"0.5\"/>",
            points.join(" ")
        )
        .unwrap();
    }
    out + "</svg>"
}

#[test]
#[ignore = "writes files to look at; run with -- --ignored"]
fn snapshot() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/render-snapshots");
    std::fs::create_dir_all(&dir).unwrap();
    let camera = Camera::default();
    let r = Twist::new(Face::R, cell_twists(Face::R)[0].0, Layer::This).unwrap();
    let mut twisted = Oracle::SOLVED;
    twisted.twist(r);
    let mut scrambled = Oracle::SOLVED;
    for (i, f) in [
        Face::R,
        Face::U,
        Face::I,
        Face::F,
        Face::O,
        Face::B,
        Face::L,
    ]
    .into_iter()
    .enumerate()
    {
        scrambled.twist(Twist::new(f, cell_twists(f)[i * 3 % 23].0, Layer::This).unwrap());
    }
    let views = [
        ("solved", Oracle::SOLVED, None),
        (
            "r-half-done",
            Oracle::SOLVED,
            Some(Motion::of_twist(r, 0.5)),
        ),
        ("r-done", twisted, None),
        ("scrambled", scrambled, None),
    ];
    let projections = [
        ("", Projection::default()),
        (
            "-perspective",
            Projection {
                fov_4d: 90.0,
                fov_3d: 30.0,
                ..Projection::default()
            },
        ),
    ];
    for (name, cell) in [
        ("gizmo-r", Face::R),
        ("gizmo-i", Face::I),
        ("gizmo-u", Face::U),
    ] {
        std::fs::write(
            dir.join(format!("{name}.svg")),
            svg_with_gizmo(cell, 2, 600.0),
        )
        .unwrap();
    }
    for (name, o, m) in views {
        for (suffix, p) in &projections {
            let file = dir.join(format!("{name}{suffix}.svg"));
            std::fs::write(file, svg(&o, m, &camera, p, 600.0)).unwrap();
        }
    }
}
