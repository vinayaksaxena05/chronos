//! Operating-system integration, behind a small platform-neutral interface.
//!
//! In window mode, window behaviour (always-on-top, borderless, click-through,
//! dragging, resizing) goes through winit via egui's viewport commands: winit
//! tracks the window's styles itself, and changing them behind its back would
//! desync it. Desktop mode's clock is a native window on the desktop layer
//! (`DesktopClock`), drawn with DirectComposition. This module also covers the
//! tray icon and its menu, a global hotkey, launching at sign-in, and keeping
//! the window reachable. All `unsafe` Windows API code lives in `windows/`.

use std::fmt;
use std::io;
use std::path::Path;
use std::process::Command;

use chronos::media::MediaButton;
use chronos::settings::{HorizontalAlign, VerticalAlign};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use self::windows::{
    DesktopClock, MEDIA_PANEL_SIZE, MediaIndicator, MediaPanel, MediaWorker, Monitor, PixelRect,
    Shell, guard_hidden_window_against_close, init_dpi_awareness, monitors, set_launch_at_startup,
    startup_state, window_is_reachable,
};

/// A request from the tray icon, its menu, the global hotkey or Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellCommand {
    OpenSettings,
    ToggleAlwaysOnTop,
    ToggleClickThrough,
    /// Desktop mode: start or finish dragging the clock to a new place.
    Reposition,
    /// Desktop mode: the desktop may have been recreated (Explorer restarted)
    /// or a scheduled retry is due; re-attach the clock if it was lost.
    ReattachDesktop,
    /// The computer woke from sleep, or the system time or time zone changed:
    /// the next clock update was scheduled under the old time, so redraw now.
    TimeChanged,
    /// The media worker published a new snapshot.
    MediaChanged,
    /// The tray menu's Quit, or Windows asking the app to close (e.g.
    /// `taskkill` without `/F`).
    Quit,
}

/// What the tray menu shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuState {
    /// Desktop mode: the clock is part of the desktop, so the window-mode
    /// items (always on top, click-through) don't apply and are hidden.
    pub desktop_mode: bool,
    /// Desktop mode: the clock is being moved ("Finish moving" in the menu).
    pub repositioning: bool,
    pub always_on_top: bool,
    pub click_through: bool,
    /// Shown next to the click-through item, e.g. `Ctrl+Alt+C`.
    pub click_through_hotkey: Option<String>,
}

/// Something that happened to the desktop clock, delivered by its window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DesktopEvent {
    /// The scheduled clock tick is due.
    Tick,
    /// The scheduled settings save is due.
    SaveDue,
    /// While repositioning: the handle is being dragged; its top-left is
    /// now at this screen position.
    Moved { x: i32, y: i32 },
    /// While repositioning: the user let go of the handle.
    Dropped,
    /// The user finished repositioning (double-click, right-click, Enter or
    /// Esc on the handle).
    RepositionDone,
    /// The pointer rested on the media indicator: open the panel.
    MediaExpand,
    /// The pointer left the indicator and panel a moment ago: close it.
    MediaCollapse,
    /// A media panel button was clicked.
    MediaButton(MediaButton),
    /// The seek slider is pressed or dragged to `fraction` (0–1) of the
    /// track; `done` when the button is released there.
    MediaSeek { fraction: f32, done: bool },
    /// The panel's arrows or the mouse wheel: show the player this many
    /// places away.
    MediaSwitch(i32),
}

/// One line of desktop clock text.
#[derive(Debug, Clone)]
pub struct TextStyle<'a> {
    pub text: &'a str,
    /// Installed font family; DirectWrite substitutes a fallback if missing.
    pub family: &'a str,
    /// CSS-style weight, 100–900.
    pub weight: u16,
    /// Size in points (DIPs), including the layout scale.
    pub size: f32,
    /// Straight (not premultiplied) RGBA, 0.0–1.0; alpha is the text opacity.
    pub rgba: [f32; 4],
}

/// Everything needed to draw the desktop clock once.
#[derive(Debug, Clone)]
pub struct DesktopScene<'a> {
    pub time: TextStyle<'a>,
    pub date: Option<TextStyle<'a>>,
    pub halign: HorizontalAlign,
    pub valign: VerticalAlign,
}

/// Whether Chronos starts when the user signs in to Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupState {
    Off,
    /// Registered. `current` is false when the registered program is another
    /// copy of Chronos (e.g. the exe was moved since).
    On {
        current: bool,
    },
    /// Registered, but switched off in Task Manager's Startup apps.
    DisabledInTaskManager,
}

/// A failed OS call, in words for the settings window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformError(pub String);

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlatformError {}

/// Opens `folder` in the system file manager.
#[cfg(windows)]
pub fn open_folder(folder: &Path) -> io::Result<()> {
    // Explorer doesn't understand forward slashes (which a `CHRONOS_CONFIG`
    // path may contain) and silently opens Documents instead.
    let folder = folder.as_os_str().to_string_lossy().replace('/', "\\");
    // Explorer's exit code is unreliable (it returns 1 on success), so only
    // a failure to start it counts as an error.
    Command::new("explorer").arg(folder).spawn().map(drop)
}

/// Opens `folder` in the system file manager.
#[cfg(not(windows))]
pub fn open_folder(folder: &Path) -> io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(folder).spawn().map(drop)
}
