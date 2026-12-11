//! Operating-system integration, behind a small platform-neutral interface.
//!
//! Window behaviour (always-on-top, borderless, click-through, dragging,
//! resizing) goes through winit via egui's viewport commands: winit tracks the
//! window's styles itself, and changing them behind its back would desync it.
//! This module covers only what winit doesn't: the tray icon and its menu, a
//! global hotkey, launching at sign-in, and keeping the window reachable.
//! All `unsafe` Windows API code lives in `windows/`.

use std::fmt;
use std::io;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use self::windows::{
    Shell, guard_hidden_window_against_close, set_launch_at_startup, startup_state,
    window_is_reachable,
};

/// A request from the tray icon, its menu, the global hotkey or Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellCommand {
    OpenSettings,
    ToggleAlwaysOnTop,
    ToggleClickThrough,
    /// The tray menu's Quit, or Windows asking the app to close (e.g.
    /// `taskkill` without `/F`).
    Quit,
}

/// What the tray menu shows as checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuState {
    pub always_on_top: bool,
    pub click_through: bool,
    /// Shown next to the click-through item, e.g. `Ctrl+Alt+C`.
    pub click_through_hotkey: Option<String>,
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
