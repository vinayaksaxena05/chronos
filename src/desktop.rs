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
use std::time::{Duration, Instant, SystemTime};

use chronos::clock::{self, ClockData, ClockEngine};
use chronos::media::{self, MediaButton, MediaCommand, MediaSession, MediaSnapshot, PlaybackState};
use chronos::settings::{
    self as config, Area, ConfigStore, DesktopSettings, DockPosition, MediaPanelMode, Rgb,
    SAVE_DELAY, Settings,
};
use chronos::utils::icon::clock_icon_rgba;
use eframe::egui;

use crate::app::Startup;
use crate::platform::{
    self, DesktopClock, DesktopEvent, DesktopScene, MEDIA_PANEL_SIZE, MediaIndicator, MediaPanel,
    MediaWorker, MenuState, Monitor, PixelRect, Shell, ShellCommand, StartupState, TextStyle,
};
use crate::renderer::font_manager::FontManager;
use crate::ui::behaviour_panel::BehaviourInfo;
use crate::ui::desktop_panel::{DesktopAction, DesktopInfo};
use crate::ui::settings_window::{
    self, ConfigInfo, SETTINGS_MIN_SIZE, SETTINGS_SIZE, SettingsInfo, SettingsUiState,
};

/// How close (in logical pixels) a dropped clock must be to a dock position
/// to snap to it.
const SNAP_DISTANCE: f32 = 40.0;
/// First and longest wait between attempts to re-attach to a new desktop.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(60);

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
    /// Why the clock is currently off the desktop (Explorer restarted and
    /// re-attaching hasn't succeeded yet); shown in Settings.
    lost: Option<String>,
    /// Set when a tick finds the clock detached; the loops re-attach it
    /// (never from inside the clock window's own message handling).
    reattach_due: bool,
    /// Wait before the next re-attach attempt; doubles up to `MAX_RETRY`.
    retry_delay: Duration,
    /// The thread that owns Windows' media sessions; `None` if it couldn't start.
    media: Option<MediaWorker>,
    /// What the media worker last reported.
    snapshot: MediaSnapshot,
    /// The app id of the session on show, so Chronos doesn't hop between apps.
    media_shown: Option<String>,
    /// The panel's position and length as last shown. Only updated while the
    /// panel is open, so a closed panel is never redrawn for a moving bar.
    media_progress: Option<(Duration, Duration)>,
    /// Whether the media panel is open (the pointer rested on the indicator).
    media_expanded: bool,
    /// Where the seek slider is being dragged to, shown instead of the
    /// playback position until it is let go.
    media_drag: Option<Duration>,
    /// A player picked by hand (the panel's arrows or the mouse wheel): shown
    /// until it closes or another player starts playing.
    media_pinned: Option<String>,
}

impl DesktopRuntime {
    /// Brings the text up to date, redraws if it changed (or `force`), and
    /// schedules the next tick.
    fn tick(&mut self, force: bool) {
        if !self.clock.is_attached() {
            // Explorer restarting destroys the desktop and our window with it;
            // `reattach` builds a new one. Nothing to draw on until then.
            if self.lost.is_none() {
                log::warn!("the clock lost its place on the desktop; re-attaching");
                self.lost = Some("reconnecting to the desktop".to_owned());
                self.reattach_due = true;
            }
            return;
        }
        // Monitors, scaling and the taskbar can change at any time, and a desktop
        // child window isn't told; re-placing every tick costs microseconds.
        let moved = !self.clock.is_repositioning()
            && clock_bounds(&self.settings).is_some_and(|bounds| self.clock.set_bounds(bounds));
        let now = clock::local_now();
        let changed = self.engine.update(now, &mut self.data);
        if changed || force || moved {
            self.draw();
        }
        let mut next = self.engine.next_update_in(now);
        if self.panel_open() {
            // The open panel's progress bar and times move once a second.
            self.place_media_indicator();
            next = next.min(Duration::from_secs(1));
        }
        self.clock.schedule_tick(next);
    }

    fn draw(&mut self) {
        if let Err(error) = self.clock.draw(&scene(&self.settings, &self.data)) {
            log::error!("{error}");
        }
        self.place_media_indicator();
    }

    /// Shows the media indicator beside the last line of text, or hides it.
    /// Cheap when nothing changed: the window only moves or redraws on change.
    /// Shown only while a media session exists.
    fn place_media_indicator(&mut self) {
        let index = self
            .media_pinned
            .as_deref()
            .and_then(|pinned| self.snapshot.index_of(pinned))
            .or_else(|| media::choose(&self.snapshot, self.media_shown.as_deref()));
        let session = index.and_then(|i| self.snapshot.sessions.get(i)).cloned();
        let count = self.snapshot.sessions.len();
        let switcher = index.filter(|_| count > 1).map(|i| (i + 1, count));
        let shown = session.as_ref().map(|s| s.app_id.clone());
        if shown != self.media_shown {
            self.media_drag = None;
            self.media_shown = shown;
        }
        let Some(session) = session else {
            self.media_expanded = false;
            self.clock.set_media_indicator(None);
            return;
        };
        if self.panel_open() {
            self.media_progress = match (self.media_drag, session.length()) {
                (Some(at), Some(end)) => Some((at, end)),
                // Whole seconds: the times show no more, and the panel is
                // redrawn at most once a second.
                _ => session
                    .progress_at(SystemTime::now())
                    .map(|(position, end)| (Duration::from_secs(position.as_secs()), end)),
            };
        }
        let panel = media_panel(&self.settings, &session, self.media_progress, switcher);
        let wanted = self.clock.text_line().and_then(|line| {
            let monitors = platform::monitors();
            let centre = (line.x + line.width / 2, line.y + line.height / 2);
            let work = monitor_at(&monitors, centre)?.work;
            Some(media_indicator(
                &self.settings,
                line,
                self.clock.dpi(),
                work,
                self.panel_open(),
                panel,
            ))
        });
        self.clock.set_media_indicator(wanted);
    }

    /// Takes the media worker's newest snapshot and shows it.
    fn media_changed(&mut self) {
        if let Some(snapshot) = self.media.as_ref().and_then(MediaWorker::take) {
            let before = std::mem::replace(&mut self.snapshot, snapshot);
            if let Some(pinned) = self.media_pinned.as_deref()
                && (self.snapshot.index_of(pinned).is_none()
                    || media::another_started(&before, &self.snapshot, pinned))
            {
                self.media_pinned = None;
            }
            self.place_media_indicator();
        }
    }

    /// Opens or closes the media panel.
    fn set_media_expanded(&mut self, expanded: bool) {
        if self.media_expanded != expanded {
            self.media_expanded = expanded;
            self.media_drag = None;
            self.place_media_indicator();
        }
    }

    /// Whether the panel shows: hovered, or set to always.
    fn panel_open(&self) -> bool {
        self.media_expanded || self.settings.desktop.media_panel == MediaPanelMode::Always
    }

    /// Shows the player `step` away from the shown one, and keeps it (see
    /// `media_pinned`).
    fn media_switch(&mut self, step: i32) {
        let next = media::step_session(&self.snapshot, self.media_shown.as_deref(), step)
            .and_then(|i| self.snapshot.sessions.get(i));
        if let Some(session) = next {
            self.media_pinned = Some(session.app_id.clone());
            self.place_media_indicator();
        }
    }

    /// The session the indicator shows.
    fn shown_session(&self) -> Option<&MediaSession> {
        let shown = self.media_shown.as_deref()?;
        self.snapshot.sessions.iter().find(|s| s.app_id == shown)
    }

    /// Sends what a panel button asks for, if the app allows it now. The
    /// panel changes when the app reports back.
    fn media_button(&mut self, button: MediaButton) {
        let Some(session) = self.shown_session() else {
            return;
        };
        if let (Some(command), Some(worker)) = (session.command_for(button), &self.media) {
            worker.send(&session.app_id, command);
        }
    }

    /// Follows the seek slider; on release, asks the app to jump there and
    /// shows the new position straight away (the worker republishes if the
    /// app refuses).
    fn media_seek(&mut self, fraction: f32, done: bool) {
        let Some(session) = self.shown_session() else {
            return;
        };
        let Some(target) = session.seek_target(f64::from(fraction)) else {
            return;
        };
        if done {
            let app_id = session.app_id.clone();
            self.media_drag = None;
            if let Some(worker) = &self.media {
                worker.send(&app_id, MediaCommand::Seek(target));
            }
            let timeline = self
                .snapshot
                .sessions
                .iter_mut()
                .find(|s| s.app_id == app_id)
                .and_then(|s| s.timeline.as_mut());
            if let Some(timeline) = timeline {
                timeline.position = target;
                timeline.updated = SystemTime::now();
            }
        } else {
            self.media_drag = Some(target);
        }
        self.place_media_indicator();
    }

    /// Applies edited settings: format, position and size, a redraw, and a
    /// debounced save.
    fn apply_settings(&mut self) {
        for issue in self.settings.validate() {
            log::warn!("setting repaired: {issue}");
        }
        self.engine
            .set_options(self.settings.clock.format_options());
        // Media turned on or off: start the worker, or stop it (that waits up
        // to half a second) and forget what it reported.
        match (self.settings.desktop.show_media, self.media.is_some()) {
            (true, false) => self.media = MediaWorker::start(),
            (false, true) => {
                self.media = None;
                self.snapshot = MediaSnapshot::default();
                self.media_pinned = None;
            }
            _ => {}
        }
        if let Some(bounds) = clock_bounds(&self.settings) {
            self.clock.set_bounds(bounds);
        }
        self.tick(true);

        self.config.mark_changed(Instant::now());
        self.clock.schedule_save(SAVE_DELAY);
    }

    /// The reposition handle is being dragged: the clock follows it.
    fn dragged(&mut self, x: i32, y: i32) {
        let bounds = PixelRect {
            x,
            y,
            ..self.clock.bounds()
        };
        self.clock.set_bounds(bounds);
        self.place_media_indicator();
    }

    /// The handle was let go: dock (or remember the custom spot) on the
    /// monitor it was dropped on, and save.
    fn dropped(&mut self) {
        let bounds = self.clock.bounds();
        let centre = (bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
        let monitors = platform::monitors();
        if let Some(monitor) = monitor_at(&monitors, centre) {
            dock_after_drop(&mut self.settings.desktop, bounds, monitor);
        }
        self.apply_settings();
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

    let Some(bounds) = clock_bounds(&startup.settings) else {
        return Outcome::Fallback("Windows reported no monitors".to_owned());
    };
    let clock = match DesktopClock::create(bounds) {
        Ok(clock) => clock,
        Err(error) => return Outcome::Fallback(error.to_string()),
    };
    let media = startup
        .settings
        .desktop
        .show_media
        .then(MediaWorker::start)
        .flatten();
    let layout = clock.layout();
    let runtime = Rc::new(RefCell::new(DesktopRuntime {
        engine: ClockEngine::new(startup.settings.clock.format_options()),
        settings: startup.settings,
        config: startup.store,
        notes: startup.notes,
        data: ClockData::default(),
        clock,
        layout,
        lost: None,
        reattach_due: false,
        retry_delay: FIRST_RETRY,
        media,
        snapshot: MediaSnapshot::default(),
        media_shown: None,
        media_progress: None,
        media_expanded: false,
        media_drag: None,
        media_pinned: None,
    }));
    install_handler(&runtime);
    runtime.borrow_mut().tick(true);

    let outcome = message_loop(&runtime, &shell);

    let mut runtime = runtime.borrow_mut();
    let DesktopRuntime {
        config, settings, ..
    } = &mut *runtime;
    config.flush(settings);
    outcome
}

/// Routes the clock window's events to the runtime. Called again whenever
/// the clock window is recreated.
fn install_handler(runtime: &Rc<RefCell<DesktopRuntime>>) {
    let weak = Rc::downgrade(runtime);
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
            DesktopEvent::Moved { x, y } => runtime.dragged(x, y),
            DesktopEvent::Dropped => runtime.dropped(),
            DesktopEvent::RepositionDone => runtime.clock.end_reposition(),
            DesktopEvent::MediaExpand => runtime.set_media_expanded(true),
            DesktopEvent::MediaCollapse => runtime.set_media_expanded(false),
            DesktopEvent::MediaButton(button) => runtime.media_button(button),
            DesktopEvent::MediaSeek { fraction, done } => runtime.media_seek(fraction, done),
            DesktopEvent::MediaSwitch(step) => runtime.media_switch(step),
        }
        true
    });
}

/// Re-attaches the clock if it lost its place on the desktop. Explorer
/// announces a restart before its new desktop is complete, so a failure is
/// retried with backoff (1 s, 2 s, 4 s … 60 s) until it works.
fn reattach(runtime: &Rc<RefCell<DesktopRuntime>>, shell: &Shell) {
    let mut state = runtime.borrow_mut();
    state.reattach_due = false;
    if state.clock.is_attached() {
        return;
    }
    let created = clock_bounds(&state.settings)
        .ok_or_else(|| "Windows reported no monitors".to_owned())
        .and_then(|bounds| DesktopClock::create(bounds).map_err(|error| error.to_string()));
    match created {
        Ok(clock) => {
            log::info!("desktop clock re-attached");
            state.layout = clock.layout();
            state.clock = clock;
            state.lost = None;
            state.retry_delay = FIRST_RETRY;
            drop(state);
            install_handler(runtime);
            runtime.borrow_mut().tick(true);
        }
        Err(error) => {
            let delay = state.retry_delay;
            log::warn!("couldn't re-attach the desktop clock yet ({error}); retrying in {delay:?}");
            state.lost = Some(format!("reconnecting to the desktop ({error})"));
            state.retry_delay = (delay * 2).min(MAX_RETRY);
            shell.schedule_reattach(delay);
        }
    }
}

/// "Move clock…" / "Finish moving".
fn toggle_reposition(runtime: &RefCell<DesktopRuntime>) {
    let clock = &mut runtime.borrow_mut().clock;
    if clock.is_repositioning() {
        clock.end_reposition();
    } else {
        clock.begin_reposition();
    }
}

/// Work that must happen outside the clock window's message handling, after
/// every message: a pending re-attach, and the tray menu's state.
fn after_message(runtime: &Rc<RefCell<DesktopRuntime>>, shell: &Shell) {
    if runtime.borrow().reattach_due {
        reattach(runtime, shell);
    }
    shell.set_menu_state(MenuState {
        desktop_mode: true,
        repositioning: runtime.borrow().clock.is_repositioning(),
        ..MenuState::default()
    });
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
                ShellCommand::Reposition => toggle_reposition(runtime),
                ShellCommand::ReattachDesktop => reattach(runtime, shell),
                ShellCommand::TimeChanged => runtime.borrow_mut().tick(true),
                ShellCommand::MediaChanged => runtime.borrow_mut().media_changed(),
                ShellCommand::OpenSettings => match open_settings(runtime, shell, &mut ui_state) {
                    SettingsClosed::Normally => {}
                    SettingsClosed::Quit => return Outcome::Quit,
                    SettingsClosed::SwitchMode => return Outcome::SwitchMode,
                },
                // Window-mode items; hidden from the desktop-mode menu.
                ShellCommand::ToggleAlwaysOnTop | ShellCommand::ToggleClickThrough => {}
            }
        }
        after_message(runtime, shell);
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
    runtime: &'a Rc<RefCell<DesktopRuntime>>,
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
                ShellCommand::Reposition => toggle_reposition(self.runtime),
                ShellCommand::ReattachDesktop => reattach(self.runtime, self.shell),
                ShellCommand::TimeChanged => self.runtime.borrow_mut().tick(true),
                ShellCommand::MediaChanged => self.runtime.borrow_mut().media_changed(),
                ShellCommand::ToggleAlwaysOnTop | ShellCommand::ToggleClickThrough => {}
            }
        }
        after_message(self.runtime, self.shell);

        let monitors: Vec<(String, String)> = platform::monitors()
            .into_iter()
            .map(|monitor| {
                let label = monitor_label(&monitor);
                (monitor.name, label)
            })
            .collect();
        let mut runtime = self.runtime.borrow_mut();
        let before = runtime.settings.clone();
        let event = {
            let DesktopRuntime {
                settings,
                config,
                notes,
                layout,
                lost,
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
                    unavailable: lost.as_deref(),
                    monitors: &monitors,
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
        if event.desktop == Some(DesktopAction::Reposition) {
            runtime.clock.begin_reposition();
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

/// The media indicator's size, glyph and gap from the text, as multiples of
/// the date size × scale: 32, 16 and 8 DIPs with the default 18-pt date. 32 DIPs
/// is above the 24-DIP minimum target size of WCAG 2.2.
const INDICATOR_SIDE: f32 = 1.8;
const INDICATOR_GLYPH: f32 = 0.9;
const INDICATOR_GAP: f32 = 0.45;

/// The media indicator beside `line` (screen pixels): a square scaled with the
/// date size, vertically centred on the line, to its right, or to its left if
/// the right side would leave the monitor's work area. Drawn in the date's
/// colour and opacity.
fn media_indicator(
    settings: &Settings,
    line: PixelRect,
    dpi: f32,
    work: PixelRect,
    expanded: bool,
    panel: MediaPanel,
) -> MediaIndicator {
    let unit = settings.typography.date_size * settings.layout.scale;
    let px = dpi / 96.0;
    let side = (unit * INDICATOR_SIDE * px).round() as i32;
    let gap = (unit * INDICATOR_GAP * px).round() as i32;
    let right = line.x + line.width + gap;
    let x = if right + side <= work.x + work.width {
        right
    } else {
        line.x - gap - side
    };
    let lowest = (work.y + work.height - side).max(work.y);
    let y = (line.y + (line.height - side) / 2).clamp(work.y, lowest);
    let a = &settings.appearance;
    let bounds = PixelRect {
        x,
        y,
        width: side,
        height: side,
    };
    let panel_size = (
        (MEDIA_PANEL_SIZE.0 * panel.scale * px).round() as i32,
        (MEDIA_PANEL_SIZE.1 * panel.scale * px).round() as i32,
    );
    MediaIndicator {
        bounds,
        glyph_size: unit * INDICATOR_GLYPH,
        rgba: rgba(a.date_color, a.date_opacity),
        panel_bounds: panel_bounds(bounds, panel_size, gap, work),
        panel,
        expanded,
    }
}

/// Where the media panel opens: below the indicator, right edges lined up,
/// kept inside the work area sideways; above the indicator when there's no
/// room below (a clock docked at the bottom of the screen).
fn panel_bounds(
    indicator: PixelRect,
    (width, height): (i32, i32),
    gap: i32,
    work: PixelRect,
) -> PixelRect {
    let rightmost = (work.x + work.width - width).max(work.x);
    let x = (indicator.x + indicator.width - width).clamp(work.x, rightmost);
    let below = indicator.y + indicator.height + gap;
    let y = if below + height <= work.y + work.height {
        below
    } else {
        (indicator.y - gap - height).max(work.y)
    };
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

/// The date size the media panel's layout is designed at (its scale 1.0).
const DESIGN_DATE_SIZE: f32 = 18.0;

/// The panel for `session`, styled from the clock's settings: the title and
/// controls in the time's colour, artist and app in the date's, on the
/// background colour at the window opacity.
fn media_panel(
    settings: &Settings,
    session: &MediaSession,
    progress: Option<(Duration, Duration)>,
    switcher: Option<(usize, usize)>,
) -> MediaPanel {
    let t = &settings.typography;
    let a = &settings.appearance;
    let (text, secondary) = panel_text(a.background_color);
    MediaPanel {
        title: session.display_title().to_owned(),
        artist: session.display_artist().map(str::to_owned),
        app: session.app_name.clone(),
        progress,
        artwork: session.artwork.clone(),
        playing: session.state == PlaybackState::Playing,
        buttons: [
            MediaButton::Previous,
            MediaButton::PlayPause,
            MediaButton::Next,
        ]
        .map(|button| session.command_for(button).is_some()),
        seekable: session.controls.seek,
        switcher,
        family: t.date_font.clone(),
        weight: t.date_weight,
        text_rgba: text,
        secondary_rgba: secondary,
        background_rgba: rgba(a.background_color, a.media_opacity),
        scale: t.date_size * settings.layout.scale / DESIGN_DATE_SIZE,
    }
}

/// Text colours that read on the panel's background, whatever the clock's own
/// colours are: light on a dark background, dark on a light one.
fn panel_text(background: Rgb) -> ([f32; 4], [f32; 4]) {
    let [r, g, b, _] = rgba(background, 1.0);
    // Rec. 709 weights on the sRGB values: plenty to pick a side.
    if 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5 {
        ([0.95, 0.95, 0.95, 1.0], [0.65, 0.65, 0.65, 1.0])
    } else {
        ([0.1, 0.1, 0.1, 1.0], [0.36, 0.36, 0.36, 1.0])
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

/// Where the desktop clock goes, in screen pixels: its dock position on its
/// monitor, or on the primary monitor if none is chosen or the chosen one
/// isn't connected. `None` only if Windows reports no monitor at all.
fn clock_bounds(settings: &Settings) -> Option<PixelRect> {
    let monitors = platform::monitors();
    let wanted = settings.desktop.monitor.as_deref();
    let monitor = monitors
        .iter()
        .find(|monitor| Some(monitor.name.as_str()) == wanted)
        .or(monitors.first())?;
    Some(place(settings, monitor))
}

/// The clock's bounds on `monitor`: sizes, margins and custom offsets are in
/// logical pixels, scaled by the monitor's DPI.
fn place(settings: &Settings, monitor: &Monitor) -> PixelRect {
    let scale = monitor.dpi / 96.0;
    let desktop = &settings.desktop;
    let size = (
        settings.layout.window_width * scale,
        settings.layout.window_height * scale,
    );
    let (x, y) = config::dock_origin(
        desktop.dock_position,
        area(monitor.work),
        size,
        (desktop.margin_x * scale, desktop.margin_y * scale),
        (desktop.custom_x * scale, desktop.custom_y * scale),
    );
    PixelRect {
        x: x.round() as i32,
        y: y.round() as i32,
        width: size.0.round() as i32,
        height: size.1.round() as i32,
    }
}

/// Records where a dragged clock was dropped: the monitor, then the nearest
/// dock position if it's close enough (and snapping is on), otherwise a
/// custom position relative to that monitor's work area.
fn dock_after_drop(desktop: &mut DesktopSettings, bounds: PixelRect, monitor: &Monitor) {
    let scale = monitor.dpi / 96.0;
    let work = area(monitor.work);
    let origin = (bounds.x as f32, bounds.y as f32);
    let size = (bounds.width as f32, bounds.height as f32);
    let margin = (desktop.margin_x * scale, desktop.margin_y * scale);

    desktop.monitor = (!monitor.primary).then(|| monitor.name.clone());
    let snapped = if desktop.snap_to_edges {
        config::snap(origin, work, size, margin, SNAP_DISTANCE * scale)
    } else {
        None
    };
    match snapped {
        Some(anchor) => desktop.dock_position = anchor,
        None => {
            desktop.dock_position = DockPosition::Custom;
            desktop.custom_x = ((origin.0 - work.x) / scale).round();
            desktop.custom_y = ((origin.1 - work.y) / scale).round();
        }
    }
}

/// The monitor whose work area is nearest `point` (containing it, usually).
fn monitor_at(monitors: &[Monitor], (x, y): (i32, i32)) -> Option<&Monitor> {
    monitors.iter().min_by_key(|monitor| {
        let w = monitor.work;
        let dx = i64::from((w.x - x).max(x - (w.x + w.width)).max(0));
        let dy = i64::from((w.y - y).max(y - (w.y + w.height)).max(0));
        dx * dx + dy * dy
    })
}

/// "Display 2 · 1280 × 1024 · 100%" (work area size and scaling).
fn monitor_label(monitor: &Monitor) -> String {
    let number = monitor.name.trim_start_matches(r"\\.\DISPLAY");
    format!(
        "Display {number} · {} × {} · {:.0}%",
        monitor.work.width,
        monitor.work.height,
        monitor.dpi / 96.0 * 100.0
    )
}

fn area(rect: PixelRect) -> Area {
    Area {
        x: rect.x as f32,
        y: rect.y as f32,
        width: rect.width as f32,
        height: rect.height as f32,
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

    /// A 1920×1080 primary at 150% with a bottom taskbar, and a 100% monitor
    /// to its left.
    fn monitors() -> [Monitor; 2] {
        [
            Monitor {
                name: r"\\.\DISPLAY1".to_owned(),
                work: PixelRect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1032,
                },
                dpi: 144.0,
                primary: true,
            },
            Monitor {
                name: r"\\.\DISPLAY2".to_owned(),
                work: PixelRect {
                    x: -1280,
                    y: 0,
                    width: 1280,
                    height: 1024,
                },
                dpi: 96.0,
                primary: false,
            },
        ]
    }

    #[test]
    fn default_placement_is_top_right_scaled_by_dpi() {
        let [primary, _] = monitors();
        let settings = Settings::default();
        let bounds = place(&settings, &primary);
        let width = (settings.layout.window_width * 1.5).round() as i32;
        assert_eq!(bounds.width, width);
        assert_eq!(bounds.x, 1920 - 48 - width);
        assert_eq!(bounds.y, 48);
    }

    #[test]
    fn dropping_near_a_corner_snaps_and_far_away_is_custom() {
        let [primary, left] = monitors();
        let mut desktop = DesktopSettings::default();
        let size = place(&Settings::default(), &left);

        // Near the second monitor's bottom-left corner (margins 32).
        let near = PixelRect {
            x: -1280 + 40,
            y: 1024 - 32 - size.height - 10,
            ..size
        };
        dock_after_drop(&mut desktop, near, &left);
        assert_eq!(desktop.dock_position, DockPosition::BottomLeft);
        assert_eq!(desktop.monitor.as_deref(), Some(r"\\.\DISPLAY2"));

        // Mid-screen on the primary: custom, in logical pixels, monitor reset.
        let far = PixelRect {
            x: 600,
            y: 450,
            ..size
        };
        dock_after_drop(&mut desktop, far, &primary);
        assert_eq!(desktop.dock_position, DockPosition::Custom);
        assert_eq!((desktop.custom_x, desktop.custom_y), (400.0, 300.0));
        assert_eq!(desktop.monitor, None);
        // And it's placed back exactly there.
        let settings = Settings {
            desktop,
            ..Settings::default()
        };
        assert_eq!(
            (place(&settings, &primary).x, place(&settings, &primary).y),
            (600, 450)
        );
    }

    fn sample_panel(settings: &Settings) -> MediaPanel {
        let session = MediaSession {
            app_id: "Spotify.exe".to_owned(),
            app_name: "Spotify".to_owned(),
            title: None,
            artist: Some("Artist".to_owned()),
            state: PlaybackState::Playing,
            controls: media::Controls::default(),
            timeline: None,
            artwork: None,
        };
        media_panel(settings, &session, None, None)
    }

    #[test]
    fn panel_shows_the_app_name_when_the_track_has_no_title() {
        let panel = sample_panel(&Settings::default());
        assert_eq!(panel.title, "Spotify");
        assert_eq!(panel.app, "Spotify");
        assert_eq!(panel.artist.as_deref(), Some("Artist"));
        assert!(panel.playing);
    }

    const WORK: PixelRect = PixelRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1032,
    };

    #[test]
    fn media_indicator_sits_right_of_the_date_scaled_by_dpi() {
        let settings = Settings::default(); // 18-pt date, scale 1
        let date = PixelRect {
            x: 1000,
            y: 150,
            width: 300,
            height: 30,
        };
        let indicator =
            media_indicator(&settings, date, 144.0, WORK, false, sample_panel(&settings));
        // 32 DIPs × 1.5, 12 DIPs gap × 1.5, vertically centred on the line.
        assert_eq!(indicator.bounds.width, 49);
        assert_eq!(indicator.bounds.height, 49);
        assert_eq!(indicator.bounds.x, 1300 + 12);
        assert_eq!(indicator.bounds.y, 150 + (30 - 49) / 2);
        assert!((indicator.glyph_size - 16.2).abs() < 0.01);
        assert_eq!(indicator.rgba[3], 0.75); // the date's opacity
    }

    #[test]
    fn media_indicator_flips_left_at_the_screen_edge_and_stays_on_screen() {
        let settings = Settings::default();
        let date = PixelRect {
            x: 1700,
            y: 0,
            width: 200,
            height: 20,
        };
        let indicator =
            media_indicator(&settings, date, 96.0, WORK, false, sample_panel(&settings));
        assert_eq!(indicator.bounds.x, 1700 - 8 - 32);
        assert_eq!(indicator.bounds.y, 0); // clamped into the work area
    }

    #[test]
    fn media_panel_opens_below_with_right_edges_lined_up() {
        let indicator = PixelRect {
            x: 1500,
            y: 100,
            width: 32,
            height: 32,
        };
        let panel = panel_bounds(indicator, (320, 180), 8, WORK);
        assert_eq!((panel.x, panel.y), (1532 - 320, 140));
        // Near the left edge: kept on screen.
        let left = PixelRect {
            x: 100,
            ..indicator
        };
        assert_eq!(panel_bounds(left, (320, 180), 8, WORK).x, 0);
    }

    #[test]
    fn media_panel_opens_upward_when_there_is_no_room_below() {
        let indicator = PixelRect {
            x: 1500,
            y: 950,
            width: 32,
            height: 32,
        };
        let panel = panel_bounds(indicator, (320, 180), 8, WORK);
        assert_eq!(panel.y, 950 - 8 - 180);
    }

    #[test]
    fn media_panel_text_reads_on_its_background_not_in_clock_colours() {
        let mut settings = Settings::default();
        // A purple time and dark-grey date, unreadable on the dark panel.
        settings.appearance.time_color = Rgb::new(0x65, 0x52, 0x7D);
        settings.appearance.date_color = Rgb::new(0x40, 0x40, 0x40);
        settings.appearance.media_opacity = 0.6;
        let dark = sample_panel(&settings);
        assert_eq!(dark.text_rgba, [0.95, 0.95, 0.95, 1.0]);
        assert_eq!(dark.background_rgba[3], 0.6);
        settings.appearance.background_color = Rgb::new(0xF0, 0xF0, 0xF0);
        let light = sample_panel(&settings);
        assert_eq!(light.text_rgba, [0.1, 0.1, 0.1, 1.0]);
        assert!(light.secondary_rgba[0] < 0.5);
    }

    #[test]
    fn media_panel_scales_with_the_date_and_keeps_its_place() {
        let settings = Settings::default();
        let date = PixelRect {
            x: 1000,
            y: 150,
            width: 300,
            height: 30,
        };
        let closed = media_indicator(&settings, date, 144.0, WORK, false, sample_panel(&settings));
        let open = media_indicator(&settings, date, 144.0, WORK, true, sample_panel(&settings));
        // 320 × 156 DIPs at 150%; opening changes nothing but `expanded`.
        assert_eq!(
            (closed.panel_bounds.width, closed.panel_bounds.height),
            (480, 234)
        );
        assert_eq!(closed.panel_bounds, open.panel_bounds);
        assert!(open.expanded && !closed.expanded);
    }

    #[test]
    fn drop_point_picks_the_nearest_monitor() {
        let monitors = monitors();
        assert_eq!(
            monitor_at(&monitors, (-10, 500)).map(|m| m.primary),
            Some(false)
        );
        assert_eq!(
            monitor_at(&monitors, (900, 1060)).map(|m| m.primary),
            Some(true)
        );
        assert!(monitor_at(&[], (0, 0)).is_none());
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
