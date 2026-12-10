//! The settings window, shown as a separate OS window (an egui viewport).
//!
//! Phase 1 contains only the About section; the General, Typography,
//! Appearance, Layout and Behaviour sections arrive with the features they
//! configure.

use eframe::egui;

const SETTINGS_SIZE: [f32; 2] = [360.0, 220.0];

/// Shows the settings window for this frame. Sets `open` to `false` when the
/// user closes it.
///
/// An immediate viewport is used so the window can borrow application state
/// directly; it only exists while it is being shown, so it is fully torn down
/// when closed.
pub fn show(ctx: &egui::Context, open: &mut bool) {
    let viewport_id = egui::ViewportId::from_hash_of("chronos_settings");
    let builder = egui::ViewportBuilder::default()
        .with_title("Chronos Settings")
        .with_inner_size(SETTINGS_SIZE)
        .with_resizable(false);

    ctx.show_viewport_immediate(viewport_id, builder, |ui, _class| {
        egui::CentralPanel::default().show(ui, |ui| {
            about_section(ui);
        });

        if ui.ctx().input(|i| i.viewport().close_requested()) {
            *open = false;
        }
    });
}

fn about_section(ui: &mut egui::Ui) {
    ui.heading("About");
    ui.add_space(4.0);

    egui::Grid::new("about_grid")
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            ui.label("Application");
            ui.label(crate::app::APP_NAME);
            ui.end_row();

            ui.label("Version");
            ui.label(env!("CARGO_PKG_VERSION"));
            ui.end_row();

            ui.label("License");
            ui.label(license_text());
            ui.end_row();
        });
}

/// The `license` field from Cargo.toml, or a clear note when none is set yet.
fn license_text() -> &'static str {
    match env!("CARGO_PKG_LICENSE") {
        "" => "Not yet specified",
        license => license,
    }
}
