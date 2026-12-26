//! Hypersolve: explore and solve the 2^4 Rubik's cube.

mod app;
mod graph;
mod panels;
mod render;
#[cfg(test)]
mod screens;
mod solver;
mod state;
mod tools;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Hypersolve")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "hypersolve",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
