//! Desktop section of the settings window: desktop mode versus window mode,
//! and the state of the desktop integration. Docking, monitor and margin
//! controls arrive in Phase 5D.

use eframe::egui;

use chronos::settings::DesktopSettings;

/// Read-only facts about the desktop integration.
pub struct DesktopInfo<'a> {
    /// The clock is currently drawn on the desktop layer.
    pub active: bool,
    /// Which desktop layout hosts it, when active.
    pub layout: Option<&'a str>,
    /// Why desktop mode couldn't be used, when it's on but not active.
    pub unavailable: Option<&'a str>,
}

/// Returns whether the user asked to try desktop mode again.
pub fn desktop_section(
    ui: &mut egui::Ui,
    desktop: &mut DesktopSettings,
    info: &DesktopInfo<'_>,
) -> bool {
    let mut retry = false;

    ui.checkbox(&mut desktop.desktop_mode, "Show the clock on the desktop")
        .on_hover_text(
            "Draws the clock over the wallpaper, under the desktop icons and behind every \
             application, with a fully transparent background.",
        );
    ui.add_space(6.0);

    match (desktop.desktop_mode, info.active) {
        (true, true) => {
            ui.label("The clock is part of the desktop: applications always cover it, and desktop icons stay clickable.");
            if let Some(layout) = info.layout {
                ui.weak(format!("Desktop host: {layout}"));
            }
        }
        (true, false) => {
            let reason = info
                .unavailable
                .unwrap_or("the desktop couldn't host the clock");
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "Desktop mode is unavailable: {reason}. The clock is shown as a floating window \
                         instead (see Behaviour)."
                    ))
                    .color(ui.visuals().warn_fg_color),
                )
                .wrap(),
            );
            retry = ui.button("Try again").clicked();
        }
        (false, true) => {
            ui.weak("Switching to window mode…");
        }
        (false, false) => {
            ui.weak("Window mode: the clock is a floating window. Its behaviour is set under Behaviour.");
        }
    }
    retry
}
