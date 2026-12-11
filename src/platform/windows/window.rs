//! Keeping the clock window reachable and closable.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
};
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, EnumThreadWindows, GWLP_WNDPROC, GetClassNameW, GetWindowRect,
    SetWindowLongPtrW, WM_CLOSE, WNDPROC,
};
use ::windows::core::BOOL;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// winit's hidden window that receives its wake-ups and timers.
const WINIT_TARGET_CLASS: &str = "Winit Thread Event Target";
/// How much of the window must be on a monitor's work area, in pixels, for
/// the user to be able to grab it.
const MIN_VISIBLE: i32 = 48;

static GUARDED: AtomicBool = AtomicBool::new(false);
static ORIGINAL_PROC: AtomicIsize = AtomicIsize::new(0);

/// Stops `WM_CLOSE` from destroying winit's hidden event-target window.
///
/// winit's hidden window is a real top-level window that passes `WM_CLOSE` to
/// `DefWindowProc`, which destroys it. Tools like `taskkill` (without `/F`)
/// send `WM_CLOSE` to every top-level window of a process, and if the hidden
/// window goes first, winit loses its wake-ups and the app freezes instead of
/// exiting. With this guard the hidden window ignores `WM_CLOSE`; the clock
/// window and the tray window still receive theirs and close the app cleanly.
///
/// Call once on the UI thread after the event loop exists.
pub fn guard_hidden_window_against_close() {
    if GUARDED.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: enumerates this thread's windows with a callback matching
    // `WNDENUMPROC`.
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(subclass_if_winit_target),
            LPARAM(0),
        );
    }
}

unsafe extern "system" fn subclass_if_winit_target(hwnd: HWND, _: LPARAM) -> BOOL {
    let mut class = [0u16; 64];
    // SAFETY: `class` is a writable buffer; the length comes from the slice.
    let length = unsafe { GetClassNameW(hwnd, &mut class) };
    let name = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    if name != WINIT_TARGET_CLASS {
        return true.into(); // keep looking
    }
    let guard: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT = close_guard;
    // SAFETY: replaces the window procedure of a window owned by this thread;
    // the original is kept and every other message is forwarded to it.
    let original = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, guard as usize as isize) };
    ORIGINAL_PROC.store(original, Ordering::SeqCst);
    log::debug!("guarded winit's hidden window against WM_CLOSE");
    false.into() // found it; stop
}

unsafe extern "system" fn close_guard(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        return LRESULT(0);
    }
    // SAFETY: `ORIGINAL_PROC` holds winit's window procedure, stored before
    // this procedure was installed.
    unsafe {
        let original: WNDPROC =
            std::mem::transmute::<isize, WNDPROC>(ORIGINAL_PROC.load(Ordering::SeqCst));
        CallWindowProcW(original, hwnd, msg, wparam, lparam)
    }
}

/// Whether enough of the window is on a monitor for the user to grab it.
/// `None` if the window handle isn't available. A saved position from a
/// monitor that's since been disconnected fails this check.
pub fn window_is_reachable(window: &impl HasWindowHandle) -> Option<bool> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);

    // SAFETY: `hwnd` is the live clock window; out-parameters are local.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        if monitor.is_invalid() {
            return Some(false);
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut window = RECT::default();
        if !GetMonitorInfoW(monitor, &mut info).as_bool()
            || GetWindowRect(hwnd, &mut window).is_err()
        {
            return None;
        }
        let work = info.rcWork;
        let visible_width = window.right.min(work.right) - window.left.max(work.left);
        let visible_height = window.bottom.min(work.bottom) - window.top.max(work.top);
        let needed_width = MIN_VISIBLE.min(window.right - window.left);
        let needed_height = MIN_VISIBLE.min(window.bottom - window.top);
        Some(visible_width >= needed_width && visible_height >= needed_height)
    }
}
