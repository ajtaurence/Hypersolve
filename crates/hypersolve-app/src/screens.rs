//! Screenshots of the whole window in a few states, rendered without a window, to
//! look at the layout: `cargo test -p hypersolve-app screens -- --ignored` writes
//! them to `target/screens/`.

use std::path::PathBuf;

use eframe::egui;
use egui_kittest::Harness;

use crate::app::App;

fn harness() -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_eframe(|cc| App::new(cc))
}

fn settle(h: &mut Harness<'_, App>) {
    for _ in 0..8 {
        h.step();
    }
}

fn save(h: &mut Harness<'_, App>, name: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screens");
    std::fs::create_dir_all(&dir).unwrap();
    let image = h.render().expect("rendered");
    image.save(dir.join(format!("{name}.png"))).unwrap();
}

#[test]
#[ignore = "renders with wgpu; writes target/screens"]
fn screens() {
    let mut h = harness();
    settle(&mut h);
    save(&mut h, "1-start");
    for (title, name) in [
        ("Sequence input", "2-sequence-input"),
        ("View", "3-view"),
        ("Info", "4-info"),
        ("Apply", "5-apply-settings"),
    ] {
        h.state_mut().show_node(title);
        settle(&mut h);
        save(&mut h, name);
    }
    h.state_mut()
        .add_and_show(crate::graph::model::CATALOG, "Paint input");
    settle(&mut h);
    save(&mut h, "6-paint");
    h.state_mut()
        .add_and_show(crate::graph::model::CATALOG, "Symmetry input");
    settle(&mut h);
    save(&mut h, "7-symmetry");
    h.state_mut()
        .add_and_show(crate::graph::model::CATALOG, "Solve");
    settle(&mut h);
    save(&mut h, "8-solve");
    h.state_mut().open_windows();
    settle(&mut h);
    save(&mut h, "9-windows");
}
