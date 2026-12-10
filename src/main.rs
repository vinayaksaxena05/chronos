// Release builds run as a GUI app with no console window; debug builds keep the
// console so `RUST_LOG=debug` output is visible during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod renderer;
mod state;
mod ui;

use chronos::settings::Settings;

fn main() -> eframe::Result {
    env_logger::init();
    log::info!("starting {} v{}", app::APP_NAME, env!("CARGO_PKG_VERSION"));

    // Phase 4 loads these from the config file.
    let settings = Settings::default();

    eframe::run_native(
        app::APP_NAME,
        app::native_options(&settings),
        Box::new(|cc| Ok(Box::new(app::ChronosApp::new(cc, settings)))),
    )
}
