//! Application controller: owns `AppState`, wires subsystems together and
//! routes user interaction. It deliberately holds no clock formatting,
//! rendering detail or Windows API code; those live in their own modules.

use chronos::clock::{self, ClockEngine};
use chronos::settings::{Settings, WINDOW_HEIGHT_RANGE, WINDOW_WIDTH_RANGE};
use eframe::egui;

use crate::renderer::clock_view::ClockView;
use crate::renderer::font_manager::FontManager;
use crate::state::AppState;
use crate::ui;

pub const APP_NAME: &str = "Chronos";

/// Smallest size the clock window may be resized to.
const MIN_WINDOW_SIZE: [f32; 2] = [*WINDOW_WIDTH_RANGE.start(), *WINDOW_HEIGHT_RANGE.start()];

/// Window and renderer configuration for the main clock window.
pub fn native_options(settings: &Settings) -> eframe::NativeOptions {
    let layout = &settings.layout;
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size([layout.window_width, layout.window_height])
            .with_min_inner_size(MIN_WINDOW_SIZE)
            // Per-pixel alpha: the background is painted with its own
            // opacity and the text with its own, so they fade independently.
            .with_transparent(true),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    }
}

pub struct ChronosApp {
    state: AppState,
    clock: ClockEngine,
    fonts: FontManager,
    clock_view: ClockView,
    /// Last window size reported by the OS, used to tell user resizes apart
    /// from size changes made in the settings window.
    observed_window_size: Option<egui::Vec2>,
}

impl ChronosApp {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings) -> Self {
        let mut fonts = FontManager::new();
        // Installing the fonts before the first frame means the named font
        // families always exist when the clock is drawn.
        fonts.apply(&cc.egui_ctx, &settings.typography);

        Self {
            clock: ClockEngine::new(settings.clock.format_options()),
            state: AppState {
                settings,
                ..AppState::default()
            },
            fonts,
            clock_view: ClockView::default(),
            observed_window_size: None,
        }
    }

    fn main_window(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        self.clock_view.show(
            ui,
            rect,
            &self.state.clock_data,
            &self.state.settings,
            &self.fonts,
        );

        // The whole window is a right-click target for the context menu.
        let response = ui.interact(
            rect,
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
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let event = ui::settings_window::show(
            ctx,
            &mut self.state.settings_ui,
            &mut self.state.settings,
            &mut self.fonts,
        );
        if event.changed {
            self.apply_settings(ctx);
        }
        if event.closed {
            self.state.settings_open = false;
            self.fonts.release_family_names();
        }
    }

    /// Pushes edited settings to the subsystems that use them. Cheap when
    /// nothing relevant changed: fonts reload only when the font selection
    /// differs, and the window is resized only when its size differs.
    fn apply_settings(&mut self, ctx: &egui::Context) {
        for issue in self.state.settings.validate() {
            log::warn!("setting repaired: {issue}");
        }
        let settings = &self.state.settings;
        self.clock.set_options(settings.clock.format_options());
        self.fonts.apply(ctx, &settings.typography);

        let wanted = egui::vec2(settings.layout.window_width, settings.layout.window_height);
        let differs = self
            .observed_window_size
            .is_none_or(|actual| (actual - wanted).abs().max_elem() > 0.5);
        if differs {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::InnerSize(wanted),
            );
        }
    }

    /// Copies the window size into the settings when the user resizes the
    /// window by dragging its edges.
    fn sync_window_size(&mut self, ctx: &egui::Context) {
        let Some(actual) = ctx.input(|i| i.viewport().inner_rect.map(|rect| rect.size())) else {
            return;
        };
        if self.observed_window_size != Some(actual) {
            self.observed_window_size = Some(actual);
            let layout = &mut self.state.settings.layout;
            layout.window_width = actual.x;
            layout.window_height = actual.y;
        }
    }
}

impl eframe::App for ChronosApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // One system clock read per frame, shared by the update and the
        // schedule below.
        let now = clock::local_now();
        self.clock.update(now, &mut self.state.clock_data);
        self.sync_window_size(ui.ctx());

        self.main_window(ui);

        if self.state.settings_open {
            let ctx = ui.ctx().clone();
            self.settings_window(&ctx);
        }

        // egui is reactive: between input events it only redraws when asked.
        // Asking for exactly one repaint at the next second (or minute)
        // boundary keeps idle CPU near zero with no timer thread. This runs
        // only while the window is shown, so a minimised clock stops ticking
        // and catches up as soon as it is restored.
        let next_tick = self.clock.next_update_in(now);
        log::trace!("frame at {now}, next tick in {next_tick:?}");
        ui.ctx().request_repaint_after(next_tick);
    }

    /// Clear to fully transparent; the clock view paints the background with
    /// the user's colour and opacity.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_opens_at_the_configured_size() {
        let mut settings = Settings::default();
        settings.layout.window_width = 400.0;
        settings.layout.window_height = 150.0;
        let options = native_options(&settings);
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(400.0, 150.0)));
        assert_eq!(
            options.viewport.min_inner_size,
            Some(egui::Vec2::from(MIN_WINDOW_SIZE))
        );
    }

    #[test]
    fn main_window_is_transparent_for_per_element_opacity() {
        let options = native_options(&Settings::default());
        assert_eq!(options.viewport.transparent, Some(true));
    }

    #[test]
    fn main_window_uses_lightweight_glow_renderer() {
        let options = native_options(&Settings::default());
        assert!(matches!(options.renderer, eframe::Renderer::Glow));
    }

    #[test]
    fn app_state_starts_with_settings_closed() {
        assert!(!AppState::default().settings_open);
    }
}
