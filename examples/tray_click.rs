//! Test helper: posts the running instance's tray window the exact message
//! Windows would send it.
//!
//! - No argument: a left click on the tray icon (`WM_APP + 1` with
//!   `WM_LBUTTONUP`), which opens Settings. Useful when the icon sits in the
//!   taskbar's hidden-icons flyout during automated testing.
//! - `taskbar-created`: Explorer's `TaskbarCreated` broadcast, which makes
//!   desktop mode check its clock and re-attach it if it was lost.
//! - `time-changed` / `resumed`: the `WM_TIMECHANGE` and "resumed from sleep"
//!   (`WM_POWERBROADCAST`) broadcasts, which make the clock redraw at once.
//!
//! ```powershell
//! cargo run --example tray_click
//! cargo run --example tray_click -- taskbar-created
//! cargo run --example tray_click -- resumed
//! ```

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, PBT_APMRESUMEAUTOMATIC, PostMessageW, RegisterWindowMessageW, WM_APP,
        WM_LBUTTONUP, WM_POWERBROADCAST, WM_TIMECHANGE,
    };
    use windows::core::{PCWSTR, w};

    let what = std::env::args().nth(1).unwrap_or_default();
    // SAFETY: a window lookup and a posted message; nothing is kept.
    unsafe {
        match FindWindowW(w!("ChronosShellWindow"), PCWSTR::null()) {
            Ok(tray) => {
                let (msg, wparam, lparam) = match what.as_str() {
                    "taskbar-created" => (RegisterWindowMessageW(w!("TaskbarCreated")), 0, 0),
                    "time-changed" => (WM_TIMECHANGE, 0, 0),
                    "resumed" => (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0),
                    _ => (WM_APP + 1, 0, WM_LBUTTONUP as isize),
                };
                let posted = PostMessageW(Some(tray), msg, WPARAM(wparam), LPARAM(lparam));
                println!("posted: {posted:?}");
            }
            Err(_) => println!("Chronos isn't running (no tray window found)"),
        }
    }
}
