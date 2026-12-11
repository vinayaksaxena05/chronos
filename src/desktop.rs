//! Desktop mode: the clock is drawn on the desktop layer, between the
//! wallpaper and the icons (work order Revision 2; docs/desktop-integration.md).
//!
//! There is no egui and no OpenGL while the clock just shows the time: a plain
//! Win32 message loop sleeps until the clock's tick timer, the save timer or
//! the tray wakes it. Settings opens a small eframe app on demand; it runs on
//! the same thread (winit's loop dispatches our windows' messages too, so the
//! clock keeps ticking) and returns when the window is closed, freeing its
//! OpenGL context.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use chronos::clock::{self, ClockData, ClockEngine};
use chronos::settings::{ConfigStore, Rgb, SAVE_DELAY, Settings};
use chronos::utils::icon::clock_icon_rgba;
use eframe::egui;

use crate::app::Startup;
use crate::platform::{
    self, DesktopClock, DesktopEvent, DesktopScene, MenuState, PixelRect, Shell, ShellCommand,
    StartupState, TextStyle,
};
use crate::renderer::font_manager::FontManager;
use crate::ui::behaviour_panel::BehaviourInfo;
use crate::ui::desktop_panel::DesktopInfo;
use crate::ui::settings_window::{
    self, ConfigInfo, SETTINGS_MIN_SIZE, SETTINGS_SIZE, SettingsInfo, SettingsUiState,
};

/// Gap from the work area's edges for the default (top-right) position,
/// in points. Phase 5D replaces this with configurable docking.
const DEFAULT_MARGIN: f32 = 32.0;
/// How a run of one mode ended.
#[derive(Debug)]
pub enum Outcome {
    Quit,
    /// The user switched between desktop and window mode.
    SwitchMode,
    /// Desktop mode couldn't start; run window mode and show why.
    Fallback(String),
}

/// Everything desktop mode keeps between messages.
struct DesktopRuntime {
    settings: Settings,
    config: ConfigStore,
    notes: Vec<String>,
    engine: ClockEngine,
    data: ClockData,
    clock: DesktopClock,
    layout: String,
    /// Set once the clock has been found detached from the desktop.
    detached: bool,
}

impl DesktopRuntime {
    /// Brings the text up to date, redraws if it changed (or `force`), and
    /// schedules the next tick.
    fn tick(&mut self, force: bool) {
        if !self.detached && !self.clock.is_attached() {
            // Explorer restarting recreates the desktop and takes our window
            // with it. Automatic recovery is Phase 5E; until then, say so.
            self.detached = true;
            let note = "The clock lost its place on the desktop (Explorer may have restarted). \
                        Quit and start Chronos again to restore it."
                .to_owned();
            log::warn!("{note}");
            self.notes.push(note);
        }
        let now = clock::local_now();
        let changed = self.engine.update(now, &mut self.data);
        if changed || force {
            self.draw();
        }
        self.clock.schedule_tick(self.engine.next_update_in(now));
    }

    fn draw(&mut self) {
        if let Err(error) = self.clock.draw(&scene(&self.settings, &self.data)) {
            log::error!("{error}");
        }
    }

    /// Applies edited settings: format, position and size, a redraw, and a
    /// debounced save.
    fn apply_settings(&mut self) {
        for issue in self.settings.validate() {
            log::warn!("setting repaired: {issue}");
        }
        self.engine
            .set_options(self.settings.clock.format_options());
        self.clock.set_bounds(clock_bounds(&self.settings));
        self.tick(true);

        self.config.mark_changed(Instant::now());
        self.clock.schedule_save(SAVE_DELAY);
    }

    fn save_due(&mut self) {
        let now = Instant::now();
        self.config.save_if_due(&self.settings, now);
        if let Some(remaining) = self.config.time_until_save(now) {
            self.clock.schedule_save(remaining);
        }
    }
}

/// Runs desktop mode until the user quits or switches mode. Returns
/// `Outcome::Fallback` without showing anything if the desktop can't host
/// the clock.
pub fn run(startup: Startup) -> Outcome {
    // In desktop mode the tray is the only way to reach Settings and Quit
    // (the clock itself never takes clicks), so it's required.
    let shell = match Shell::new(None) {
        Ok(shell) => shell,
        Err(error) => {
            return Outcome::Fallback(format!(
                "the tray icon, needed to reach Settings in desktop mode, couldn't be created ({error})"
            ));
        }
    };
    shell.set_menu_state(MenuState {
        desktop_mode: true,
        ..MenuState::default()
    });

    let clock = match DesktopClock::create(clock_bounds(&startup.settings)) {
        Ok(clock) => clock,
        Err(error) => return Outcome::Fallback(error.to_string()),
    };
    let layout = clock.layout();
    let runtime = Rc::new(RefCell::new(DesktopRuntime {
        engine: ClockEngine::new(startup.settings.clock.format_options()),
        settings: startup.settings,
        config: startup.store,
        notes: startup.notes,
        data: ClockData::default(),
        clock,
        layout,
        detached: false,
    }));

    let weak = Rc::downgrade(&runtime);
    runtime.borrow_mut().clock.set_handler(move |event| {
        let Some(runtime) = weak.upgrade() else {
            return true;
        };
        // Timers are only dispatched between our own uses of the state, so
        // this borrow succeeds; if it ever didn't, the window retries shortly.
        let Ok(mut runtime) = runtime.try_borrow_mut() else {
            return false;
        };
        match event {
            DesktopEvent::Tick => runtime.tick(false),
            DesktopEvent::SaveDue => runtime.save_due(),
        }
        true
    });
    runtime.borrow_mut().tick(true);

    let outcome = message_loop(&runtime, &shell);

    let mut runtime = runtime.borrow_mut();
    let DesktopRuntime {
        config, settings, ..
    } = &mut *runtime;
    config.flush(settings);
    outcome
}

/// Sleeps in `GetMessageW` until something happens; handles tray commands
/// after every message.
fn message_loop(runtime: &Rc<RefCell<DesktopRuntime>>, shell: &Shell) -> Outcome {
    use ::windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, TranslateMessage,
    };

    let mut ui_state = SettingsUiState::default();
    let mut msg = MSG::default();
    loop {
        // SAFETY: standard message pump on this thread's message queue.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            // WM_QUIT (0) or an error (-1): end cleanly.
            return Outcome::Quit;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        for command in shell.take_commands() {
            match command {
                ShellCommand::Quit => return Outcome::Quit,
                ShellCommand::OpenSettings => match open_settings(runtime, shell, &mut ui_state) {
                    SettingsClosed::Normally => {}
                    SettingsClosed::Quit => return Outcome::Quit,
                    SettingsClosed::SwitchMode => return Outcome::SwitchMode,
                },
                // Window-mode items; hidden from the desktop-mode menu.
                ShellCommand::ToggleAlwaysOnTop | ShellCommand::ToggleClickThrough => {}
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsClosed {
    Normally,
    Quit,
    SwitchMode,
}

/// Shows the settings window until it's closed.
fn open_settings(
    runtime: &Rc<RefCell<DesktopRuntime>>,
    shell: &Shell,
    ui_state: &mut SettingsUiState,
) -> SettingsClosed {
    let closed = Cell::new(SettingsClosed::Normally);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Chronos Settings")
            .with_inner_size(SETTINGS_SIZE)
            .with_min_inner_size(SETTINGS_MIN_SIZE)
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: clock_icon_rgba(64),
                width: 64,
                height: 64,
            })),
        renderer: eframe::Renderer::Glow,
        run_and_return: true,
        centered: true,
        ..Default::default()
    };

    let result = eframe::run_native(
        "Chronos Settings",
        options,
        Box::new(|cc| {
            // eframe's event loop (and winit's hidden window) exists from here on.
            platform::guard_hidden_window_against_close();
            shell.set_egui(Some(cc.egui_ctx.clone()));
            let mut fonts = FontManager::new();
            fonts.apply(&cc.egui_ctx, &runtime.borrow().settings.typography);
            Ok(Box::new(SettingsApp {
                runtime,
                shell,
                ui_state,
                fonts,
                startup_state: Some(platform::startup_state().map_err(|e| e.to_string())),
                closed: &closed,
            }))
        }),
    );
    shell.set_egui(None);
    settings_window::reset_on_close(ui_state);
    if let Err(error) = result {
        log::error!("the settings window failed: {error}");
        runtime
            .borrow_mut()
            .notes
            .push(format!("The settings window couldn't open: {error}"));
    }
    closed.get()
}

/// The settings window in desktop mode: the whole eframe app, alive only
/// while Settings is open. Edits apply to the desktop clock immediately.
struct SettingsApp<'a> {
    runtime: &'a RefCell<DesktopRuntime>,
    shell: &'a Shell,
    ui_state: &'a mut SettingsUiState,
    fonts: FontManager,
    startup_state: Option<Result<StartupState, String>>,
    closed: &'a Cell<SettingsClosed>,
}

impl eframe::App for SettingsApp<'_> {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        for command in self.shell.take_commands() {
            match command {
                ShellCommand::Quit => {
                    self.closed.set(SettingsClosed::Quit);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                ShellCommand::OpenSettings => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                ShellCommand::ToggleAlwaysOnTop | ShellCommand::ToggleClickThrough => {}
            }
        }

        let mut runtime = self.runtime.borrow_mut();
        let before = runtime.settings.clone();
        let event = {
            let DesktopRuntime {
                settings,
                config,
                notes,
                layout,
                ..
            } = &mut *runtime;
            let info = SettingsInfo {
                config: ConfigInfo {
                    path: config.path(),
                    save_error: config.last_error(),
                    notes,
                },
                behaviour: BehaviourInfo {
                    startup: self.startup_state.as_ref(),
                    tray_error: None,
                    hotkey_error: None,
                    click_through_active: false,
                },
                desktop: DesktopInfo {
                    active: true,
                    layout: Some(layout),
                    unavailable: None,
                },
            };
            let mut event = Default::default();
            egui::CentralPanel::default().show(ui, |ui| {
                event =
                    settings_window::contents(ui, self.ui_state, settings, &mut self.fonts, &info);
            });
            event
        };

        if runtime.settings != before {
            if runtime.settings.typography != before.typography {
                self.fonts.apply(&ctx, &runtime.settings.typography);
            }
            if !runtime.settings.desktop.desktop_mode {
                self.closed.set(SettingsClosed::SwitchMode);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            runtime.apply_settings();
        }
        if let Some(enabled) = event.set_launch_at_startup {
            self.startup_state = Some(
                platform::set_launch_at_startup(enabled)
                    .and_then(|()| platform::startup_state())
                    .map_err(|e| e.to_string()),
            );
        }
        if event.open_config_folder
            && let Some(folder) = runtime.config.path().and_then(|path| path.parent())
            && let Err(error) = platform::open_folder(folder)
        {
            log::warn!("could not open {}: {error}", folder.display());
        }
    }
}

/// The desktop clock's text and styling for one draw.
fn scene<'a>(settings: &'a Settings, data: &'a ClockData) -> DesktopScene<'a> {
    let t = &settings.typography;
    let a = &settings.appearance;
    let scale = settings.layout.scale;
    DesktopScene {
        time: TextStyle {
            text: data.time_text(),
            family: &t.time_font,
            weight: t.time_weight,
            size: t.time_size * scale,
            rgba: rgba(a.time_color, a.time_opacity),
        },
        date: data.date_text().map(|text| TextStyle {
            text,
            family: &t.date_font,
            weight: t.date_weight,
            size: t.date_size * scale,
            rgba: rgba(a.date_color, a.date_opacity),
        }),
        halign: settings.layout.horizontal_align,
        valign: settings.layout.vertical_align,
    }
}

fn rgba(colour: Rgb, opacity: f32) -> [f32; 4] {
    [
        f32::from(colour.r) / 255.0,
        f32::from(colour.g) / 255.0,
        f32::from(colour.b) / 255.0,
        opacity.clamp(0.0, 1.0),
    ]
}

/// Where the desktop clock goes, in screen pixels: its saved position if it
/// has one, otherwise the top-right of the primary monitor's work area.
/// Interim placement until Phase 5D's docking and monitor selection.
fn clock_bounds(settings: &Settings) -> PixelRect {
    let (work, dpi) = platform::primary_work_area();
    let scale = dpi / 96.0;
    let layout = &settings.layout;
    let width = (layout.window_width * scale).round() as i32;
    let height = (layout.window_height * scale).round() as i32;
    let margin = (DEFAULT_MARGIN * scale).round() as i32;

    let saved = layout
        .window_x
        .zip(layout.window_y)
        .filter(|_| settings.behaviour.remember_position)
        .map(|(x, y)| ((x * scale).round() as i32, (y * scale).round() as i32));
    let (x, y) = saved.unwrap_or((work.x + work.width - width - margin, work.y + margin));
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_become_straight_rgba_with_opacity() {
        assert_eq!(rgba(Rgb::new(255, 0, 51), 0.5), [1.0, 0.0, 0.2, 0.5]);
        assert_eq!(rgba(Rgb::new(0, 0, 0), 2.0)[3], 1.0);
    }

    #[test]
    fn scene_uses_settings_and_clock_text() {
        let settings = Settings::default();
        let mut data = ClockData::default();
        ClockEngine::default().update(
            chrono::NaiveDate::from_ymd_opt(2026, 12, 11)
                .and_then(|d| d.and_hms_opt(1, 24, 35))
                .expect("valid"),
            &mut data,
        );
        let scene = scene(&settings, &data);
        assert_eq!(scene.time.text, "01:24:35");
        assert_eq!(scene.time.family, "Arial");
        assert_eq!(scene.time.size, 64.0);
        assert_eq!(
            scene.date.as_ref().map(|d| d.text),
            Some("Friday, 11 December 2026")
        );
        assert_eq!(scene.date.as_ref().map(|d| d.rgba[3]), Some(0.75));
    }

    #[test]
    fn hidden_date_is_not_drawn() {
        let mut settings = Settings::default();
        settings.clock.show_date = false;
        let mut data = ClockData::default();
        ClockEngine::new(settings.clock.format_options()).update(clock::local_now(), &mut data);
        assert!(scene(&settings, &data).date.is_none());
    }
}
