//! The tray icon, its menu and the global hotkey.
//!
//! All three are owned by one hidden window with its own window procedure.
//! It lives on the UI thread, so winit's message loop delivers its messages:
//! no extra thread, and nothing runs until the user clicks or presses the
//! hotkey. The window procedure queues a `ShellCommand` and wakes egui; the
//! controller handles it in its next frame.
//!
//! The window is an ordinary hidden top-level window rather than a
//! message-only one, because only top-level windows receive the
//! `TaskbarCreated` broadcast needed to restore the icon after Explorer
//! restarts. As a top-level window it also receives `WM_CLOSE` from
//! `taskkill`, which it turns into a clean Quit.

use std::cell::{Cell, RefCell};
use std::mem::size_of;
use std::sync::atomic::Ordering;

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HGDIOBJ};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey, VK_F1,
};
use ::windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW,
    HICON, HMENU, ICONINFO, KillTimer, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    PBT_APMRESUMEAUTOMATIC, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_APP, WM_CLOSE, WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_POWERBROADCAST,
    WM_RBUTTONUP, WM_TIMECHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use ::windows::core::{PCWSTR, w};
use eframe::egui;

use chronos::settings::{Hotkey, HotkeyKey};
use chronos::utils::icon::clock_icon_rgba;

use super::super::{MenuState, PlatformError, ShellCommand};
use super::wide;
use super::window::QUIT_TARGET;

/// Message the tray icon sends to the hidden window.
const TRAY_CALLBACK: u32 = WM_APP + 1;
/// Posted by the media worker when a new snapshot is ready.
const MEDIA_UPDATE: u32 = WM_APP + 2;
const TRAY_ICON_ID: u32 = 1;
const HOTKEY_ID: i32 = 1;
/// Timer on the tray window that asks the app to re-attach the desktop clock.
const REATTACH_TIMER: usize = 1;

const MENU_SETTINGS: usize = 1;
const MENU_ALWAYS_ON_TOP: usize = 2;
const MENU_CLICK_THROUGH: usize = 3;
const MENU_QUIT: usize = 4;
const MENU_REPOSITION: usize = 5;

/// State shared with the window procedure, which reaches it through the
/// window's `GWLP_USERDATA`. Only touched on the UI thread; cells keep every
/// borrow short so a re-entrant message can't conflict with one in progress.
struct Shared {
    /// The tray window, posted a wake-up when a command is queued.
    hwnd: HWND,
    commands: RefCell<Vec<ShellCommand>>,
    menu: RefCell<MenuState>,
    /// egui to wake when a command arrives, while an egui window is running.
    /// Desktop mode's own message loop needs no waking: it checks for
    /// commands after every message it dispatches.
    egui: RefCell<Option<egui::Context>>,
    /// `TaskbarCreated`, broadcast when Explorer (re)starts.
    taskbar_created: u32,
    icon: Cell<HICON>,
}

impl Shared {
    fn push(&self, command: ShellCommand) {
        self.commands.borrow_mut().push(command);
        if let Some(egui) = self.egui.borrow().as_ref() {
            egui.request_repaint_of(egui::ViewportId::ROOT);
        } else {
            // Sent messages (the tray callback, Explorer's broadcasts) are
            // handled inside `GetMessageW` without making it return, so desktop
            // mode's loop wouldn't see the command until some later message.
            // SAFETY: posting to our own window.
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// The tray icon, its menu and the click-through hotkey. Dropping it removes
/// the icon and releases the hotkey.
pub struct Shell {
    hwnd: HWND,
    shared: *mut Shared,
    hotkey_registered: bool,
}

impl Shell {
    /// Creates the hidden window and adds the tray icon. `egui`, if given, is
    /// woken whenever a command arrives (see `set_egui`).
    pub fn new(egui: Option<&egui::Context>) -> Result<Self, PlatformError> {
        // SAFETY: plain Win32 calls with valid, null-terminated strings and
        // a window procedure that matches `WNDPROC`. `shared` is a leaked Box
        // owned by `Shell` and freed in `Drop` after the window is destroyed
        // and `GWLP_USERDATA` cleared, so the window procedure never sees a
        // dangling pointer.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: w!("ChronosShellWindow"),
                ..Default::default()
            };
            // Fails harmlessly with "class already exists" if registered before.
            RegisterClassExW(&class);

            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("ChronosShellWindow"),
                w!("Chronos tray"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?;

            let shared = Box::into_raw(Box::new(Shared {
                hwnd,
                commands: RefCell::new(Vec::new()),
                menu: RefCell::new(MenuState::default()),
                egui: RefCell::new(egui.cloned()),
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                icon: Cell::new(create_icon().unwrap_or_default()),
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared as isize);

            let shell = Self {
                hwnd,
                shared,
                hotkey_registered: false,
            };
            if !shell.add_icon() {
                return Err(PlatformError(
                    "Windows refused to add the tray icon".to_owned(),
                ));
            }
            // Close requests reaching winit's hidden window are forwarded here.
            QUIT_TARGET.store(hwnd.0 as isize, Ordering::SeqCst);
            Ok(shell)
        }
    }

    /// The egui context to wake when a command arrives, or `None` while no
    /// egui window is running.
    pub fn set_egui(&self, egui: Option<egui::Context>) {
        *self.shared().egui.borrow_mut() = egui;
    }

    /// Commands queued since the last call, oldest first.
    pub fn take_commands(&self) -> Vec<ShellCommand> {
        self.shared().commands.take()
    }

    /// Queues `ShellCommand::ReattachDesktop` after `delay`, replacing any
    /// pending one. The tray window survives Explorer restarts, unlike the
    /// desktop clock, so retries are timed here.
    pub fn schedule_reattach(&self, delay: std::time::Duration) {
        let ms = delay.as_millis().clamp(10, 3_600_000) as u32;
        // SAFETY: our own window and timer id.
        unsafe {
            SetTimer(Some(self.hwnd), REATTACH_TIMER, ms, None);
        }
    }

    /// What the tray menu shows as checked the next time it opens.
    pub fn set_menu_state(&self, state: MenuState) {
        *self.shared().menu.borrow_mut() = state;
    }

    /// Registers `hotkey` as the global click-through shortcut, replacing any
    /// previous one; `None` removes it. Fails if another program already uses
    /// the combination.
    pub fn set_hotkey(&mut self, hotkey: Option<&Hotkey>) -> Result<(), PlatformError> {
        // SAFETY: `self.hwnd` is our live window; the id is ours.
        unsafe {
            if self.hotkey_registered {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
                self.hotkey_registered = false;
            }
            if let Some(hotkey) = hotkey {
                RegisterHotKey(
                    Some(self.hwnd),
                    HOTKEY_ID,
                    modifiers(hotkey) | MOD_NOREPEAT,
                    virtual_key(hotkey.key),
                )
                .map_err(|_| {
                    PlatformError(format!("{hotkey} is already used by another program"))
                })?;
                self.hotkey_registered = true;
            }
        }
        Ok(())
    }

    fn shared(&self) -> &Shared {
        // SAFETY: `shared` is valid from `new` until `drop`.
        unsafe { &*self.shared }
    }

    fn add_icon(&self) -> bool {
        add_icon(self.hwnd, self.shared().icon.get())
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // SAFETY: tears down in reverse order of creation. `GWLP_USERDATA` is
        // cleared before the window is destroyed, so the window procedure
        // stops using `shared` before it's freed.
        let _ = QUIT_TARGET.compare_exchange(
            self.hwnd.0 as isize,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        unsafe {
            let data = icon_data(self.hwnd, HICON::default());
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if self.hotkey_registered {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let shared = Box::from_raw(self.shared);
            if !shared.icon.get().is_invalid() {
                let _ = DestroyIcon(shared.icon.get());
            }
        }
    }
}

/// Tells the app a new media snapshot is ready. Safe from any thread: it only
/// posts a message to the current tray window (which changes when Chronos
/// switches between desktop and window mode).
pub(super) fn post_media_update() {
    let tray = QUIT_TARGET.load(Ordering::SeqCst);
    if tray != 0 {
        // SAFETY: posting to our own window; fails harmlessly if it's gone.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(tray as *mut _)),
                MEDIA_UPDATE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` is either 0 or the `Shared` set up in
    // `Shell::new`, which outlives the window's use of it (see `Drop`).
    let shared = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    let Some(shared) = (unsafe { shared.as_ref() }) else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };

    match msg {
        TRAY_CALLBACK => {
            match lparam.0 as u32 {
                WM_LBUTTONUP => shared.push(ShellCommand::OpenSettings),
                WM_RBUTTONUP => {
                    if let Some(command) = show_menu(hwnd, shared) {
                        shared.push(command);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 == HOTKEY_ID as usize => {
            shared.push(ShellCommand::ToggleClickThrough);
            LRESULT(0)
        }
        // `taskkill` (without /F) and similar tools close an app by sending
        // WM_CLOSE to its top-level windows. Quit cleanly instead of letting
        // DefWindowProc destroy this window.
        WM_CLOSE => {
            shared.push(ShellCommand::Quit);
            LRESULT(0)
        }
        WM_TIMECHANGE => {
            log::info!("the system time changed; redrawing the clock");
            shared.push(ShellCommand::TimeChanged);
            LRESULT(0)
        }
        WM_POWERBROADCAST if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize => {
            log::info!("resumed from sleep; redrawing the clock");
            shared.push(ShellCommand::TimeChanged);
            LRESULT(1)
        }
        MEDIA_UPDATE => {
            shared.push(ShellCommand::MediaChanged);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REATTACH_TIMER => {
            // SAFETY: our own one-shot timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), REATTACH_TIMER);
            }
            shared.push(ShellCommand::ReattachDesktop);
            LRESULT(0)
        }
        // Explorer (re)started: the old taskbar and desktop are gone, taking
        // the tray icon and the desktop clock with them.
        _ if msg == shared.taskbar_created && msg != 0 => {
            let restored = add_icon(hwnd, shared.icon.get());
            log::info!("Explorer announced a new taskbar; tray icon restored: {restored}");
            shared.push(ShellCommand::ReattachDesktop);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Shows the tray menu at the cursor and returns the chosen command.
fn show_menu(hwnd: HWND, shared: &Shared) -> Option<ShellCommand> {
    let state = shared.menu.borrow().clone();
    let click_through_label = match &state.click_through_hotkey {
        Some(hotkey) => format!("Click-through\t{hotkey}"),
        None => "Click-through".to_owned(),
    };
    let click_through_label = wide(&click_through_label);
    let checked = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };

    // SAFETY: the menu is created, shown and destroyed here; the label
    // buffers outlive the calls that read them.
    unsafe {
        let menu: HMENU = CreatePopupMenu().ok()?;
        let mut built = AppendMenuW(menu, MF_STRING, MENU_SETTINGS, w!("Settings…"));
        // In desktop mode the clock is part of the desktop: it's never on top
        // and never takes clicks, so those window-mode items don't apply.
        if state.desktop_mode {
            built = built.and_then(|()| {
                AppendMenuW(
                    menu,
                    MF_STRING,
                    MENU_REPOSITION,
                    if state.repositioning {
                        w!("Finish moving")
                    } else {
                        w!("Move clock…")
                    },
                )
            });
        } else {
            built = built
                .and_then(|()| AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()))
                .and_then(|()| {
                    AppendMenuW(
                        menu,
                        MF_STRING | checked(state.always_on_top),
                        MENU_ALWAYS_ON_TOP,
                        w!("Always on top"),
                    )
                })
                .and_then(|()| {
                    AppendMenuW(
                        menu,
                        MF_STRING | checked(state.click_through),
                        MENU_CLICK_THROUGH,
                        PCWSTR(click_through_label.as_ptr()),
                    )
                });
        }
        let built = built
            .and_then(|()| AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()))
            .and_then(|()| AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit Chronos")));
        if built.is_err() {
            let _ = DestroyMenu(menu);
            return None;
        }

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        // Documented requirement for tray menus: the owner must be in the
        // foreground, or the menu won't close when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            cursor.x,
            cursor.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        match chosen.0 as usize {
            MENU_SETTINGS => Some(ShellCommand::OpenSettings),
            MENU_ALWAYS_ON_TOP => Some(ShellCommand::ToggleAlwaysOnTop),
            MENU_CLICK_THROUGH => Some(ShellCommand::ToggleClickThrough),
            MENU_QUIT => Some(ShellCommand::Quit),
            MENU_REPOSITION => Some(ShellCommand::Reposition),
            _ => None,
        }
    }
}

fn icon_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip("Chronos".encode_utf16()) {
        *slot = unit;
    }
    data
}

fn add_icon(hwnd: HWND, icon: HICON) -> bool {
    let data = icon_data(hwnd, icon);
    // SAFETY: `data` is fully initialised and sized.
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool()
}

/// The generated clock icon at the system's small-icon size.
fn create_icon() -> Option<HICON> {
    // SAFETY: bitmaps are created from a buffer of exactly size×size×4 bytes
    // and deleted once the icon (which copies them) exists.
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).clamp(16, 64) as u32;
        let mut pixels = clock_icon_rgba(size);
        // Icons want BGRA.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let colour = CreateBitmap(
            size as i32,
            size as i32,
            1,
            32,
            Some(pixels.as_ptr().cast()),
        );
        let mask_bits = vec![0u8; (size * size / 8) as usize];
        let mask = CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            Some(mask_bits.as_ptr().cast()),
        );
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: colour,
        });
        let _ = DeleteObject(HGDIOBJ(colour.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon.ok()
    }
}

fn modifiers(hotkey: &Hotkey) -> HOT_KEY_MODIFIERS {
    let mut modifiers = HOT_KEY_MODIFIERS(0);
    for (held, flag) in [
        (hotkey.ctrl, MOD_CONTROL),
        (hotkey.alt, MOD_ALT),
        (hotkey.shift, MOD_SHIFT),
        (hotkey.win, MOD_WIN),
    ] {
        if held {
            modifiers |= flag;
        }
    }
    modifiers
}

/// Windows virtual-key code: letters and digits are their ASCII codes.
fn virtual_key(key: HotkeyKey) -> u32 {
    match key {
        HotkeyKey::Letter(letter) => letter as u32,
        HotkeyKey::Digit(digit) => u32::from(b'0' + digit),
        HotkeyKey::Function(n) => u32::from(VK_F1.0) + u32::from(n) - 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_keys_match_windows_codes() {
        assert_eq!(virtual_key(HotkeyKey::Letter('C')), 0x43);
        assert_eq!(virtual_key(HotkeyKey::Digit(7)), 0x37);
        assert_eq!(virtual_key(HotkeyKey::Function(1)), 0x70);
        assert_eq!(virtual_key(HotkeyKey::Function(24)), 0x87);
    }

    #[test]
    fn modifiers_combine() {
        let hotkey: Hotkey = "Ctrl+Shift+Win+K".parse().expect("valid");
        assert_eq!(modifiers(&hotkey), MOD_CONTROL | MOD_SHIFT | MOD_WIN);
    }
}
