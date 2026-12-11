//! Test helper: simulates a left click on Chronos's tray icon by posting the
//! running instance's tray window the exact message Windows sends for one
//! (`WM_APP + 1` with `WM_LBUTTONUP`), which opens Settings. Useful when the
//! icon sits in the taskbar's hidden-icons flyout during automated testing.
//!
//! ```powershell
//! cargo run --example tray_click
//! ```

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, PostMessageW, WM_APP, WM_LBUTTONUP,
    };
    use windows::core::{PCWSTR, w};

    // SAFETY: a window lookup and a posted message; nothing is kept.
    unsafe {
        match FindWindowW(w!("ChronosShellWindow"), PCWSTR::null()) {
            Ok(tray) => {
                let posted = PostMessageW(
                    Some(tray),
                    WM_APP + 1,
                    WPARAM(0),
                    LPARAM(WM_LBUTTONUP as isize),
                );
                println!("tray click posted: {posted:?}");
            }
            Err(_) => println!("Chronos isn't running (no tray window found)"),
        }
    }
}
