# Vendored crates

Third-party crates built here against the egui version the app uses, until their
upstream releases catch up. Remove each once upstream supports our egui.

| Crate | Upstream | Version | Change |
|---|---|---|---|
| egui-snarl | https://github.com/zakarumych/egui-snarl (commit 40d0893) | 0.13.0 | egui 0.37 → 0.38; standalone Cargo.toml (no demo, examples or egui-probe); a plain click on a node selects only it (upstream needs Shift), marked `Hypersolve:` in `src/ui.rs` |
| egui-scale | https://github.com/zakarumych/egui-scale | 0.7.0 (crates.io) | egui 0.37 → 0.38 |

Both are MIT OR Apache-2.0; the license files are kept alongside (egui-scale ships none; it has the same author and license, so it carries egui-snarl's).
