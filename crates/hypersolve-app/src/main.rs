//! Hypersolve: explore and solve the 2^4 Rubik's cube.

mod app;
mod frontier;
mod panels;
mod problem;
mod render;
#[cfg(test)]
mod screens;
mod search;
mod state;
mod tools;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Hypersolve")
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "hypersolve",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
