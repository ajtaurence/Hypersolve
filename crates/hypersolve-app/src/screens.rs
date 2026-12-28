//! The whole window in a few states, driven by clicks and rendered without a window,
//! to look at the layout: `cargo test -p hypersolve-app screens -- --ignored` writes
//! them to `target/screens/`.

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use hypersolve_core::notation::parse_sequence;

use crate::app::App;

fn harness() -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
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
    settle(h);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screens");
    std::fs::create_dir_all(&dir).unwrap();
    let image = h.render().expect("rendered");
    image.save(dir.join(format!("{name}.png"))).unwrap();
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

fn finish(h: &mut Harness<'_, App>) {
    while h.state().searching() {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    settle(h);
}

#[test]
#[ignore = "renders with wgpu and loads solver tables; writes target/screens"]
fn screens() {
    let mut h = harness();
    h.state_mut().settings().limits.time = Some(3.0);
    save(&mut h, "1-start");

    // Solve a scramble.
    h.state_mut().problem().from.twists = parse_sequence("RU IF2 LB UO DF RB OU IR").unwrap();
    save(&mut h, "2-from");
    click(&mut h, "Find paths");
    finish(&mut h);
    assert!(h.query_by_label("Continue from here").is_some());
    h.key_press(egui::Key::End);
    save(&mut h, "3-solved");
    // The two ends' choices, and the caption saying the puzzle is solved.
    assert_eq!(h.get_all_by_label("Solved").count(), 3);

    // Continue from the third step.
    h.key_press(egui::Key::Home);
    for _ in 0..3 {
        settle(&mut h);
        h.key_press(egui::Key::ArrowRight);
    }
    settle(&mut h);
    click(&mut h, "Continue from here");
    assert_eq!(h.state_mut().problem().from.twists.len(), 11);

    // Shorten a sequence, and swap back.
    h.state_mut().problem().from.twists = parse_sequence("RU RU UF UB LF OB2 LF'").unwrap();
    settle(&mut h);
    h.get_all_by_label("Shorten").next().unwrap().click();
    settle(&mut h);
    finish(&mut h);
    save(&mut h, "4-shortened");

    // More paths than there is time for.
    h.state_mut().settings().limits.wanted = 1000;
    h.state_mut().settings().limits.time = Some(1.0);
    h.state_mut().problem().to.twists = parse_sequence("RU IF2 LB UO DF").unwrap();
    settle(&mut h);
    click(&mut h, "Find paths");
    finish(&mut h);
    save(&mut h, "4b-more");
    h.state_mut().settings().limits.wanted = 1;

    // Paint, then details and settings.
    h.get_all_by_label("Painted").next().unwrap().click();
    save(&mut h, "5-paint");
    h.get_all_by_label("Random").next().unwrap().click();
    settle(&mut h);
    click(&mut h, "Find paths");
    finish(&mut h);
    save(&mut h, "6-random");
    click(&mut h, "⚙ Settings");
    save(&mut h, "7-settings");

    click(&mut h, "❓ Help");
    save(&mut h, "8-help");
}
