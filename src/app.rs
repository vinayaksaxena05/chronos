//! Application controller: owns `AppState`, wires subsystems together and
//! routes user interaction. It deliberately holds no clock formatting,
//! rendering detail or Windows API code; those live in their own modules.

use std::time::Instant;

use chronos::clock::{self, ClockEngine};
use chronos::settings::{
    self, ConfigSource, ConfigStore, Hotkey, SAVE_DELAY, Settings, WINDOW_HEIGHT_RANGE,
    WINDOW_WIDTH_RANGE,
};
use chronos::utils::paths;
use eframe::egui;

use crate::behaviour::{self, WindowBehaviour};
use crate::platform::{self, MenuState, Shell, ShellCommand, StartupState};
use crate::renderer::clock_view::ClockView;
use crate::renderer::font_manager::FontManager;
use crate::state::AppState;
use crate::ui;
use crate::ui::behaviour_panel::BehaviourInfo;
use crate::ui::desktop_panel::{DesktopAction, DesktopInfo};
use crate::ui::settings_window::{ConfigInfo, SettingsInfo};

pub const APP_NAME: &str = "Chronos";

/// Smallest size the clock window may be resized to.
const MIN_WINDOW_SIZE: [f32; 2] = [*WINDOW_WIDTH_RANGE.start(), *WINDOW_HEIGHT_RANGE.start()];

/// Window and renderer configuration for the main clock window.
pub fn native_options(settings: &Settings) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: behaviour::viewport_builder(settings, APP_NAME)
            .with_min_inner_size(MIN_WINDOW_SIZE),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    }
}

/// Everything loaded before the window opens.
pub struct Startup {
    pub settings: Settings,
    pub store: ConfigStore,
    /// Problems with the config file, shown in the settings window.
    pub notes: Vec<String>,
}

/// Loads the settings from the config file. Never fails: every problem falls
/// back to defaults and is reported in `Startup::notes`.
pub fn load_startup() -> Startup {
    let Some(path) = paths::config_file() else {
        let note = "No application data folder was found, so settings are kept for this \
                    session only."
            .to_owned();
        log::warn!("{note}");
        return Startup {
            settings: Settings::default(),
            store: ConfigStore::new(None, SAVE_DELAY),
            notes: vec![note],
        };
    };

    let report = settings::load(&path);
    let mut notes = report.issues;
    let mut store = ConfigStore::new(Some(path), SAVE_DELAY);
    match report.source {
        ConfigSource::File => log::info!("settings loaded from {}", display_path(&store)),
        ConfigSource::Missing => {
            // Write the defaults once so the file exists where users look for it.
            log::info!("no config file yet; creating {}", display_path(&store));
            store.save_now(&report.settings);
        }
        ConfigSource::Unusable { reason, backup } => {
            let note = match backup {
                Some(backup) => format!(
                    "{reason}. It was renamed to {} and the default settings are in use.",
                    backup.display()
                ),
                None => format!("{reason}. The default settings are in use."),
            };
            notes.insert(0, note);
        }
    }
    for note in &notes {
        log::warn!("config: {note}");
    }

    Startup {
        settings: report.settings,
        store,
        notes,
    }
}

fn display_path(store: &ConfigStore) -> String {
    store
        .path()
        .map_or_else(|| "(none)".to_owned(), |path| path.display().to_string())
}

/// The global click-through shortcut as last registered.
#[derive(Debug, Default)]
struct HotkeyStatus {
    /// The setting text that was last registered (or attempted).
    applied: Option<String>,
    error: Option<String>,
}

/// Window mode: runs the floating clock window until it's closed or the user
/// switches to desktop mode. `unavailable` is why desktop mode isn't in use
/// although it's switched on, shown in Settings → Desktop and About.
pub fn run_window_mode(
    mut startup: Startup,
    unavailable: Option<String>,
) -> eframe::Result<crate::desktop::Outcome> {
    if let Some(reason) = &unavailable {
        log::warn!("desktop mode unavailable: {reason}");
        startup.notes.insert(
            0,
            format!("Desktop mode is unavailable: {reason}. Using window mode."),
        );
    }
    let switch = std::cell::Cell::new(false);
    let options = native_options(&startup.settings);
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(ChronosApp::new(cc, startup, unavailable, &switch)))),
    )?;
    Ok(if switch.get() {
        crate::desktop::Outcome::SwitchMode
    } else {
        crate::desktop::Outcome::Quit
    })
}

pub struct ChronosApp<'a> {
    /// Set when the user switches to desktop mode; the window then closes.
    switch_mode: &'a std::cell::Cell<bool>,
    /// Why desktop mode isn't in use although it's switched on.
    desktop_unavailable: Option<String>,
    state: AppState,
    clock: ClockEngine,
    fonts: FontManager,
    clock_view: ClockView,
    config: ConfigStore,
    window: WindowBehaviour,
    /// The tray icon and hotkey; `None` if Windows refused to create them, in
    /// which case click-through stays off (there'd be no way to undo it).
    shell: Option<Shell>,
    shell_error: Option<String>,
    hotkey: HotkeyStatus,
    /// Read from the registry each time the settings window opens.
    startup_state: Option<Result<StartupState, String>>,
}

impl<'a> ChronosApp<'a> {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        startup: Startup,
        desktop_unavailable: Option<String>,
        switch_mode: &'a std::cell::Cell<bool>,
    ) -> Self {
        let mut fonts = FontManager::new();
        // Installing the fonts before the first frame means the named font
        // families always exist when the clock is drawn.
        fonts.apply(&cc.egui_ctx, &startup.settings.typography);

        platform::guard_hidden_window_against_close();
        let (shell, shell_error) = match Shell::new(Some(&cc.egui_ctx)) {
            Ok(shell) => (Some(shell), None),
            Err(error) => {
                log::error!("tray icon unavailable: {error}");
                (None, Some(error.to_string()))
            }
        };

        Self {
            switch_mode,
            desktop_unavailable,
            clock: ClockEngine::new(startup.settings.clock.format_options()),
            window: WindowBehaviour::new(&startup.settings),
            state: AppState {
                settings: startup.settings,
                config_notes: startup.notes,
                ..AppState::default()
            },
            fonts,
            clock_view: ClockView::default(),
            config: startup.store,
            shell,
            shell_error,
            hotkey: HotkeyStatus::default(),
            startup_state: None,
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

        // The whole window is the target for the context menu and, when
        // borderless, for moving and resizing.
        let response = ui.interact(
            rect,
            ui.make_persistent_id("main_window_area"),
            egui::Sense::click_and_drag(),
        );
        self.window
            .handle_pointer(ui, &response, &self.state.settings);
        response.context_menu(|ui| {
            if ui.button("Settings…").clicked() {
                self.open_settings(ui.ctx());
                ui.close();
            }
            if ui.button("Quit").clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn open_settings(&mut self, ctx: &egui::Context) {
        if self.state.settings_open {
            ctx.send_viewport_cmd_to(
                ui::settings_window::viewport_id(),
                egui::ViewportCommand::Focus,
            );
        } else {
            self.state.settings_open = true;
            self.refresh_startup_state();
        }
    }

    fn refresh_startup_state(&mut self) {
        self.startup_state = Some(platform::startup_state().map_err(|error| error.to_string()));
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let desktop_was_on = self.state.settings.desktop.desktop_mode;
        let info = SettingsInfo {
            config: ConfigInfo {
                path: self.config.path(),
                save_error: self.config.last_error(),
                notes: &self.state.config_notes,
            },
            behaviour: BehaviourInfo {
                startup: self.startup_state.as_ref(),
                tray_error: self.shell_error.as_deref(),
                hotkey_error: self.hotkey.error.as_deref(),
                click_through_active: self.window.click_through_active(),
            },
            desktop: DesktopInfo {
                active: false,
                layout: None,
                unavailable: self.desktop_unavailable.as_deref(),
                monitors: &[],
            },
        };
        let event = ui::settings_window::show(
            ctx,
            &mut self.state.settings_ui,
            &mut self.state.settings,
            &mut self.fonts,
            &info,
        );
        if event.changed {
            self.apply_settings(ctx);
            self.config.mark_changed(Instant::now());
        }
        // Switching on desktop mode (or retrying it) ends window mode; the
        // settings are saved on exit and desktop mode starts from them.
        let desktop_now_on = self.state.settings.desktop.desktop_mode;
        if (desktop_now_on && !desktop_was_on)
            || (desktop_now_on && event.content.desktop == Some(DesktopAction::Retry))
        {
            self.switch_mode.set(true);
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
        let closed = event.closed;
        let event = event.content;
        if let Some(enabled) = event.set_launch_at_startup {
            if let Err(error) = platform::set_launch_at_startup(enabled) {
                log::error!("{error}");
                self.startup_state = Some(Err(error.to_string()));
            } else {
                self.refresh_startup_state();
            }
        }
        if event.open_config_folder
            && let Some(folder) = self.config.path().and_then(|path| path.parent())
            && let Err(error) = platform::open_folder(folder)
        {
            log::warn!("could not open {}: {error}", folder.display());
        }
        if closed {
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
        let actual = ctx.input(|i| i.viewport().inner_rect.map(|rect| rect.size()));
        if actual.is_none_or(|actual| (actual - wanted).abs().max_elem() > 0.5) {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::InnerSize(wanted),
            );
        }
    }

    /// Handles clicks on the tray icon and menu, the hotkey, and Windows
    /// asking the app to close.
    fn handle_shell_commands(&mut self, ctx: &egui::Context) {
        let Some(shell) = &self.shell else {
            return;
        };
        for command in shell.take_commands() {
            log::debug!("shell command {command:?}");
            let behaviour = &mut self.state.settings.behaviour;
            match command {
                ShellCommand::OpenSettings => self.open_settings(ctx),
                ShellCommand::ToggleAlwaysOnTop => {
                    behaviour.always_on_top = !behaviour.always_on_top;
                    self.config.mark_changed(Instant::now());
                }
                ShellCommand::ToggleClickThrough => {
                    behaviour.click_through = !behaviour.click_through;
                    self.config.mark_changed(Instant::now());
                }
                // TimeChanged: queuing it already requested a repaint, which reads
                // the clock afresh and reschedules the next one.
                ShellCommand::Reposition
                | ShellCommand::ReattachDesktop
                | ShellCommand::TimeChanged
                | ShellCommand::MediaChanged => {}
                ShellCommand::Quit => {
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Registers the click-through hotkey when the setting changes.
    fn apply_hotkey(&mut self) {
        let wanted = &self.state.settings.behaviour.click_through_hotkey;
        if self.hotkey.applied.as_ref() == Some(wanted) {
            return;
        }
        self.hotkey.applied = Some(wanted.clone());
        let Some(shell) = &mut self.shell else {
            return;
        };
        // Validation keeps the setting either empty or a valid hotkey.
        let hotkey = wanted.parse::<Hotkey>().ok();
        self.hotkey.error = shell.set_hotkey(hotkey.as_ref()).err().map(|error| {
            log::warn!("click-through hotkey: {error}");
            error.to_string()
        });
    }

    /// Keeps the tray menu's check marks in step with the settings.
    fn update_menu(&self) {
        if let Some(shell) = &self.shell {
            let behaviour = &self.state.settings.behaviour;
            let hotkey_works =
                self.hotkey.error.is_none() && !behaviour.click_through_hotkey.is_empty();
            shell.set_menu_state(MenuState {
                desktop_mode: false,
                repositioning: false,
                always_on_top: behaviour.always_on_top,
                click_through: self.window.click_through_active(),
                click_through_hotkey: hotkey_works.then(|| behaviour.click_through_hotkey.clone()),
            });
        }
    }
}

impl eframe::App for ChronosApp<'_> {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // One system clock read per frame, shared by the update and the
        // schedule below.
        let now = clock::local_now();
        self.clock.update(now, &mut self.state.clock_data);

        self.handle_shell_commands(&ctx);
        self.apply_hotkey();
        self.window
            .apply(&ctx, &self.state.settings, self.shell.is_some());
        self.update_menu();
        if let Some(note) = self
            .window
            .ensure_reachable(&ctx, platform::window_is_reachable(frame))
        {
            log::warn!("{note}");
            self.state.config_notes.push(note);
        }
        if self.window.sync_geometry(&ctx, &mut self.state.settings) {
            self.config.mark_changed(Instant::now());
        }

        self.main_window(ui);

        if self.state.settings_open {
            self.settings_window(&ctx);
        }

        let instant = Instant::now();
        self.config.save_if_due(&self.state.settings, instant);

        // egui is reactive: between input events it only redraws when asked.
        // Asking for exactly one repaint at the next clock tick (or at the
        // pending save, if that is sooner) keeps idle CPU near zero with no
        // timer thread. The tray and hotkey wake it directly when used. This
        // runs only while the window is shown, so a minimised clock stops
        // ticking and catches up when restored.
        let next_tick = self.clock.next_update_in(now);
        let next_wake = self
            .config
            .time_until_save(instant)
            .map_or(next_tick, |save| save.min(next_tick));
        log::trace!("frame at {now}, next wake in {next_wake:?}");
        ctx.request_repaint_after(next_wake);
    }

    /// Clear to fully transparent; the clock view paints the background with
    /// the user's colour and opacity.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Writes any unsaved change before the process exits. The tray icon is
    /// removed when `shell` is dropped.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.config.flush(&self.state.settings);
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
