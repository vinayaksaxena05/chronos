//! Finds the window that hosts the desktop's wallpaper layer, so the clock can
//! live between the wallpaper and the icons. See docs/desktop-integration.md.
//!
//! The host is discovered from the window structure each time, never from the
//! Windows version or a saved window handle:
//!
//! - **24H2+ layout** (verified on Windows 11 build 26300): `Progman` holds the
//!   icon view (`SHELLDLL_DefView`) and, once asked, the wallpaper `WorkerW` as
//!   children. The clock becomes a child of `Progman`, directly below the
//!   icon view.
//! - **Classic layout** (Windows 10, Windows 11 before 24H2): the icon view is
//!   inside a top-level `WorkerW`; the wallpaper is the next top-level `WorkerW`
//!   in Z-order. The clock becomes a child of that wallpaper `WorkerW`.
//!
//! Either way the clock is a child of the desktop, so every application window
//! is above it by construction: no topmost or bottom-of-Z-order tricks.

use std::fmt;

use ::windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use ::windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetWindowRect, IsWindow, SMTO_ABORTIFHUNG,
    SMTO_NORMAL, SendMessageTimeoutW,
};
use ::windows::core::{BOOL, PCWSTR, w};

use super::super::PlatformError;

/// Undocumented, but used by every wallpaper engine since Windows 8: asks
/// Explorer to create the wallpaper `WorkerW` if it doesn't exist yet.
const SPAWN_WALLPAPER_WORKERW: u32 = 0x052C;
/// How long to wait for Explorer to answer, so a hung Explorer can't hang
/// Chronos.
const EXPLORER_TIMEOUT_MS: u32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopLayout {
    /// Windows 11 24H2 and later.
    ProgmanChildren,
    /// Windows 10 and Windows 11 before 24H2.
    Classic,
}

impl fmt::Display for DesktopLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ProgmanChildren => "Windows 11 24H2+ desktop (Progman)",
            Self::Classic => "classic desktop (WorkerW)",
        })
    }
}

/// Where the desktop clock window goes.
#[derive(Debug, Clone, Copy)]
pub struct DesktopHost {
    /// The clock's parent window.
    pub parent: HWND,
    /// The sibling the clock is placed directly below in the parent's child
    /// Z-order (the icon view), if the layout needs it.
    pub below: Option<HWND>,
    /// The window holding the icon view. Interactive windows (the media
    /// indicator) go here, *above* the icon view, so they receive input:
    /// Progman on 24H2+ (the same as `parent`), the icon `WorkerW` on the
    /// classic layout.
    pub icons: HWND,
    pub layout: DesktopLayout,
}

impl DesktopHost {
    /// Discovers the desktop host. Fails if Explorer isn't running or uses a
    /// layout Chronos doesn't recognise; the caller then falls back to window
    /// mode and says so.
    pub fn discover() -> Result<Self, PlatformError> {
        // Test seam, debug builds only: exercise the window-mode fallback on a
        // machine where desktop mode would otherwise work.
        #[cfg(debug_assertions)]
        if std::env::var_os("CHRONOS_SIMULATE_NO_DESKTOP").is_some() {
            return Err(PlatformError(
                "simulated for testing (CHRONOS_SIMULATE_NO_DESKTOP)".to_owned(),
            ));
        }

        // SAFETY: window lookups and a message with a timeout; no pointers
        // are kept beyond the calls.
        unsafe {
            let progman = FindWindowW(w!("Progman"), PCWSTR::null()).map_err(|_| {
                PlatformError(
                    "the Windows desktop (Progman) wasn't found; is Explorer running?".to_owned(),
                )
            })?;

            let mut result = 0usize;
            let answered = SendMessageTimeoutW(
                progman,
                SPAWN_WALLPAPER_WORKERW,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL | SMTO_ABORTIFHUNG,
                EXPLORER_TIMEOUT_MS,
                Some(&mut result),
            );
            if answered.0 == 0 {
                log::warn!("Explorer didn't answer the wallpaper-layer request in time");
            }

            let (owner, icon_view) = find_icon_view(progman).ok_or_else(|| {
                PlatformError("the desktop icon view (SHELLDLL_DefView) wasn't found".to_owned())
            })?;

            let host = if owner == progman {
                Self {
                    parent: progman,
                    below: Some(icon_view),
                    icons: owner,
                    layout: DesktopLayout::ProgmanChildren,
                }
            } else {
                let wallpaper = FindWindowExW(None, Some(owner), w!("WorkerW"), PCWSTR::null())
                    .map_err(|_| {
                        PlatformError("the wallpaper layer (WorkerW) wasn't found".to_owned())
                    })?;
                Self {
                    parent: wallpaper,
                    below: None,
                    icons: owner,
                    layout: DesktopLayout::Classic,
                }
            };
            log::info!("desktop host: {} ({:?})", host.layout, host.parent.0);
            Ok(host)
        }
    }

    /// Whether the host windows still exist. Explorer recreates them when it
    /// restarts, which invalidates this host.
    pub fn is_valid(&self) -> bool {
        // SAFETY: IsWindow accepts any value.
        unsafe {
            IsWindow(Some(self.parent)).as_bool()
                && self
                    .below
                    .is_none_or(|below| IsWindow(Some(below)).as_bool())
        }
    }

    /// The parent's top-left corner in screen pixels. The host spans the
    /// virtual screen, which may start left of or above the primary monitor.
    pub fn origin(&self) -> (i32, i32) {
        origin_of(self.parent)
    }

    /// Like `origin`, for `icons`.
    pub fn icons_origin(&self) -> (i32, i32) {
        origin_of(self.icons)
    }
}

fn origin_of(window: HWND) -> (i32, i32) {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a local out-parameter.
    let _ = unsafe { GetWindowRect(window, &mut rect) };
    (rect.left, rect.top)
}

/// The window containing `SHELLDLL_DefView`, and the icon view itself.
/// `Progman` is checked first, since that's the 24H2+ layout.
fn find_icon_view(progman: HWND) -> Option<(HWND, HWND)> {
    // SAFETY: lookups only.
    unsafe {
        if let Ok(view) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
        {
            return Some((progman, view));
        }
        let mut found: Option<(HWND, HWND)> = None;
        let _ = EnumWindows(Some(find_view_owner), LPARAM(&mut found as *mut _ as isize));
        found
    }
}

unsafe extern "system" fn find_view_owner(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `Option<(HWND, HWND)>` passed by `find_icon_view`,
    // alive for the duration of EnumWindows.
    unsafe {
        if let Ok(view) = FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), PCWSTR::null()) {
            *(lparam.0 as *mut Option<(HWND, HWND)>) = Some((hwnd, view));
            return false.into(); // stop
        }
    }
    true.into()
}
