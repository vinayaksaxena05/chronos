//! Windows implementation of the platform layer. Every `unsafe` Win32 call in
//! Chronos is in this module tree.

mod desktop_host;
mod desktop_window;
mod media_art;
mod media_panel;
mod media_window;
mod media_worker;
mod startup;
mod transparency;
mod tray;
mod window;

pub use desktop_window::{DesktopClock, Monitor, PixelRect, monitors};
pub use media_panel::SIZE as MEDIA_PANEL_SIZE;
pub use media_window::{MediaIndicator, MediaPanel};
pub use media_worker::MediaWorker;
pub use startup::{set_launch_at_startup, startup_state};
pub use tray::Shell;
pub use window::{guard_hidden_window_against_close, window_is_reachable};

use super::PlatformError;

impl From<::windows::core::Error> for PlatformError {
    fn from(error: ::windows::core::Error) -> Self {
        PlatformError(error.message().trim_end().to_owned())
    }
}

/// Declares per-monitor-v2 DPI awareness, so the desktop clock works in real
/// pixels on every monitor. Must run before any window is created; winit
/// would otherwise only set it once eframe starts. Failure (e.g. already set)
/// is harmless.
pub fn init_dpi_awareness() {
    use ::windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: a process-wide flag with a constant argument.
    if let Err(error) =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
    {
        log::debug!("DPI awareness not changed: {}", error.message());
    }
}

/// `text` as a null-terminated UTF-16 string for Win32.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
