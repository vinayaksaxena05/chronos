//! Application controller: owns `AppState`, wires subsystems together and
//! routes user interaction. It deliberately holds no clock formatting,
//! rendering detail or Windows API code; those live in their own modules.

use eframe::egui;

use crate::state::AppState;
use crate::ui;

pub const APP_NAME: &str = "Chronos";

/// Initial clock window size, in logical points.
const DEFAULT_WINDOW_SIZE: [f32; 2] = [320.0, 110.0];
/// Smallest size the clock window may be resized to.
const MIN_WINDOW_SIZE: [f32; 2] = [160.0, 60.0];

/// Window and renderer configuration for the main clock window.
pub fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size(DEFAULT_WINDOW_SIZE)
            .with_min_inner_size(MIN_WINDOW_SIZE),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    }
}

pub struct ChronosApp {
    state: AppState,
}

impl ChronosApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self {
            state: AppState::default(),
        }
    }

    /// Main window content. Phase 2 replaces the title text with the clock
    /// view from the renderer module.
    fn main_window(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                ui.heading(APP_NAME);
            });

            // The whole window is a right-click target for the context menu.
            let response = ui.interact(
                ui.max_rect(),
                ui.make_persistent_id("main_window_area"),
                egui::Sense::click(),
            );
            response.context_menu(|ui| {
                if ui.button("Settings…").clicked() {
                    self.state.settings_open = true;
                    ui.close();
                }
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

impl eframe::App for ChronosApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // No `request_repaint` here: egui is reactive, so it only redraws on
        // input or window events and idles at ~0% CPU in between. Phase 2
        // adds a single scheduled repaint at each clock tick.
        self.main_window(ui);

        if self.state.settings_open {
            ui::settings_window::show(ui.ctx(), &mut self.state.settings_open);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_has_expected_initial_and_minimum_size() {
        let options = native_options();
        assert_eq!(
            options.viewport.inner_size,
            Some(egui::Vec2::from(DEFAULT_WINDOW_SIZE))
        );
        assert_eq!(
            options.viewport.min_inner_size,
            Some(egui::Vec2::from(MIN_WINDOW_SIZE))
        );
    }

    #[test]
    fn main_window_uses_lightweight_glow_renderer() {
        assert!(matches!(native_options().renderer, eframe::Renderer::Glow));
    }

    #[test]
    fn app_state_starts_with_settings_closed() {
        assert!(!AppState::default().settings_open);
    }
}
