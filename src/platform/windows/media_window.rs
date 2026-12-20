//! The media indicator's window. Unlike the clock (a disabled window *below*
//! the desktop icon view, so it never gets input), this is a child of the
//! window holding the icon view, placed *above* it, so it can receive hover
//! and clicks. Clicks outside it still reach the desktop. Both were measured
//! with `examples/media_probe.rs` (docs/media-integration.md §3).
//!
//! Its content is drawn by the clock's `Compositor`, with the same devices;
//! this file only creates, places and answers the window.

use std::mem::size_of;

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_TOP, IDC_ARROW, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SWP_NOACTIVATE, SetWindowPos, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_CHILD,
    WS_EX_NOACTIVATE, WS_VISIBLE,
};
use ::windows::core::{Result, w};

use super::desktop_window::PixelRect;

/// What the media indicator shows and where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaIndicator {
    /// In screen pixels.
    pub bounds: PixelRect,
    /// The glyph's size in DIPs.
    pub glyph_size: f32,
    /// Straight (not premultiplied) RGBA, 0.0–1.0.
    pub rgba: [f32; 4],
}

/// Creates the indicator's window as a child of `owner` (the window holding
/// the icon view). It's placed by `place`.
pub fn create(owner: HWND) -> Result<HWND> {
    // SAFETY: standard window creation; the class is registered once
    // (re-registering fails harmlessly).
    unsafe {
        let instance = GetModuleHandleW(None)?;
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("ChronosMediaIndicator"),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("ChronosMediaIndicator"),
            w!("Chronos media"),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            1,
            1,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// Moves the window to `bounds` (screen pixels), on top of its siblings, so
/// above the icon view. `owner_origin` is the owner's top-left on screen.
pub fn place(hwnd: HWND, bounds: PixelRect, owner_origin: (i32, i32)) {
    // SAFETY: our own window.
    let placed = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            bounds.x - owner_origin.0,
            bounds.y - owner_origin.1,
            bounds.width,
            bounds.height,
            SWP_NOACTIVATE,
        )
    };
    if let Err(error) = placed {
        log::warn!("couldn't place the media indicator: {}", error.message());
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        // Clicking the indicator never takes focus from the app in front.
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
