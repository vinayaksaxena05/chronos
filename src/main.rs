// Release builds run as a GUI app with no console window; debug builds keep the
// console so `RUST_LOG=debug` output is visible during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod behaviour;
mod desktop;
mod platform;
mod renderer;
mod state;
mod ui;

use desktop::Outcome;

fn main() -> eframe::Result {
    env_logger::init();
    log::info!("starting {} v{}", app::APP_NAME, env!("CARGO_PKG_VERSION"));
    // Before any window exists, so the desktop clock works in real pixels.
    platform::init_dpi_awareness();

    // Each mode runs until the user quits or switches mode. Settings are saved
    // when a mode ends and reloaded when the next one starts.
    let mut desktop_unavailable: Option<String> = None;
    loop {
        let startup = app::load_startup();
        let outcome = if startup.settings.desktop.desktop_mode && desktop_unavailable.is_none() {
            desktop::run(startup)
        } else {
            app::run_window_mode(startup, desktop_unavailable.take())?
        };
        match outcome {
            Outcome::Quit => return Ok(()),
            Outcome::SwitchMode => {}
            // Never silently: window mode shows why desktop mode isn't used.
            Outcome::Fallback(reason) => desktop_unavailable = Some(reason),
        }
    }
}
