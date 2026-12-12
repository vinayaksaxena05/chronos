//! Test helper: posts the running instance's tray window the exact message
//! Windows would send it.
//!
//! - No argument: a left click on the tray icon (`WM_APP + 1` with
//!   `WM_LBUTTONUP`), which opens Settings. Useful when the icon sits in the
//!   taskbar's hidden-icons flyout during automated testing.
//! - `taskbar-created`: Explorer's `TaskbarCreated` broadcast, which makes
//!   desktop mode check its clock and re-attach it if it was lost.
//!
//! ```powershell
//! cargo run --example tray_click
//! cargo run --example tray_click -- taskbar-created
//! ```

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, PostMessageW, RegisterWindowMessageW, WM_APP, WM_LBUTTONUP,
    };
    use windows::core::{PCWSTR, w};

    let taskbar_created = std::env::args().nth(1).as_deref() == Some("taskbar-created");
    // SAFETY: a window lookup and a posted message; nothing is kept.
    unsafe {
        match FindWindowW(w!("ChronosShellWindow"), PCWSTR::null()) {
            Ok(tray) => {
                let posted = if taskbar_created {
                    let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
                    PostMessageW(Some(tray), msg, WPARAM(0), LPARAM(0))
                } else {
                    PostMessageW(
                        Some(tray),
                        WM_APP + 1,
                        WPARAM(0),
                        LPARAM(WM_LBUTTONUP as isize),
                    )
                };
                println!("posted: {posted:?}");
            }
            Err(_) => println!("Chronos isn't running (no tray window found)"),
        }
    }
}
