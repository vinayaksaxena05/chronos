// Release builds run as a GUI app with no console window; debug builds keep the
// console so `RUST_LOG=debug` output is visible during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod behaviour;
mod platform;
mod renderer;
mod state;
mod ui;

fn main() -> eframe::Result {
    env_logger::init();
    log::info!("starting {} v{}", app::APP_NAME, env!("CARGO_PKG_VERSION"));

    let startup = app::load_startup();

    eframe::run_native(
        app::APP_NAME,
        app::native_options(&startup.settings),
        Box::new(|cc| Ok(Box::new(app::ChronosApp::new(cc, startup)))),
    )
}
