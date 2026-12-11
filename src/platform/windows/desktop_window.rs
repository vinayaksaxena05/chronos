//! The desktop clock: a child window of the desktop host whose only content is
//! a transparent DirectComposition surface (see `transparency.rs`).
//!
//! It never receives mouse input: the desktop icon view lies above it and
//! covers the whole desktop, so clicks go to the icons and the desktop as
//! usual (measured in Phase 5A). It's also created disabled, so even a stray
//! message can't make it take focus.
//!
//! Timers drive everything: one fires at the next clock tick, one at the next
//! debounced settings save. The window procedure turns them into
//! `DesktopEvent`s for the controller's handler.

use std::mem::size_of;
use std::time::Duration;

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromRect,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetParent, GetWindowLongPtrW,
    IsWindow, KillTimer, RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer,
    SetWindowLongPtrW, SetWindowPos, WM_TIMER, WNDCLASSEXW, WS_CHILD, WS_DISABLED,
    WS_EX_NOACTIVATE, WS_VISIBLE,
};
use ::windows::core::w;

use super::super::{DesktopEvent, DesktopScene, PlatformError};
use super::desktop_host::DesktopHost;
use super::transparency::Compositor;

const TICK_TIMER: usize = 1;
const SAVE_TIMER: usize = 2;

/// Handles an event; returns `false` if it couldn't right now, in which case
/// the same event is delivered again shortly.
type Handler = Box<dyn FnMut(DesktopEvent) -> bool>;

/// Delay before re-delivering an event the handler couldn't take.
const RETRY_MS: u32 = 50;

/// A rectangle in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The clock drawn on the desktop layer.
pub struct DesktopClock {
    hwnd: HWND,
    host: DesktopHost,
    compositor: Compositor,
    bounds: PixelRect,
    /// Leaked `Box<Handler>` reachable from the window procedure; freed in
    /// `Drop` after it's detached from the window.
    handler: *mut Handler,
}

impl DesktopClock {
    /// Finds the desktop host and creates the clock in it at `bounds`.
    pub fn create(bounds: PixelRect) -> Result<Self, PlatformError> {
        let host = DesktopHost::discover()?;
        let (origin_x, origin_y) = host.origin();

        // SAFETY: standard window creation; the class is registered once
        // (re-registering fails harmlessly). The handler pointer is cleared
        // from the window before it's freed (see Drop).
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: w!("ChronosDesktopClock"),
                ..Default::default()
            };
            RegisterClassExW(&class);

            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("ChronosDesktopClock"),
                w!("Chronos"),
                WS_CHILD | WS_VISIBLE | WS_DISABLED,
                bounds.x - origin_x,
                bounds.y - origin_y,
                bounds.width,
                bounds.height,
                Some(host.parent),
                None,
                Some(instance.into()),
                None,
            )?;
            if let Some(below) = host.below {
                // Directly below the icon view: above the wallpaper, under the icons.
                SetWindowPos(
                    hwnd,
                    Some(below),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                )?;
            }

            let compositor = match Compositor::new(hwnd) {
                Ok(compositor) => compositor,
                Err(error) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(PlatformError(format!(
                        "DirectComposition isn't available: {}",
                        error.message()
                    )));
                }
            };

            let handler: *mut Handler = Box::into_raw(Box::new(Box::new(|_| true) as Handler));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, handler as isize);
            log::info!("desktop clock attached ({}) at {bounds:?}", host.layout);
            Ok(Self {
                hwnd,
                host,
                compositor,
                bounds,
                handler,
            })
        }
    }

    /// What `DesktopEvent`s are delivered to. Called from the window
    /// procedure, i.e. from the thread's message loop. Returning `false`
    /// means "busy": the event is delivered again shortly.
    pub fn set_handler(&mut self, handler: impl FnMut(DesktopEvent) -> bool + 'static) {
        // SAFETY: `self.handler` is valid until Drop; the window procedure
        // only uses it while dispatching a message, never during this call.
        unsafe { *self.handler = Box::new(handler) };
    }

    pub fn layout(&self) -> String {
        self.host.layout.to_string()
    }

    /// Whether the clock is still on the desktop. Explorer restarting
    /// destroys the host (and with it this window).
    pub fn is_attached(&self) -> bool {
        // SAFETY: queries that accept any window handle.
        unsafe {
            self.host.is_valid()
                && IsWindow(Some(self.hwnd)).as_bool()
                && GetParent(self.hwnd).is_ok_and(|parent| parent == self.host.parent)
        }
    }

    /// Effective DPI of the monitor the clock is on.
    pub fn dpi(&self) -> f32 {
        dpi_at(self.bounds)
    }

    /// Moves or resizes the clock.
    pub fn set_bounds(&mut self, bounds: PixelRect) {
        if bounds == self.bounds {
            return;
        }
        let (origin_x, origin_y) = self.host.origin();
        // SAFETY: our own window.
        let moved = unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                bounds.x - origin_x,
                bounds.y - origin_y,
                bounds.width,
                bounds.height,
                SWP_NOACTIVATE | ::windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
            )
        };
        if let Err(error) = moved {
            log::warn!("couldn't move the desktop clock: {}", error.message());
        }
        self.bounds = bounds;
    }

    /// Redraws the clock.
    pub fn draw(&mut self, scene: &DesktopScene<'_>) -> Result<(), PlatformError> {
        let dpi = self.dpi();
        self.compositor
            .draw(
                self.bounds.width as u32,
                self.bounds.height as u32,
                dpi,
                scene,
            )
            .map_err(|error| {
                PlatformError(format!("drawing the clock failed: {}", error.message()))
            })
    }

    /// Delivers `DesktopEvent::Tick` after `delay`, replacing any pending tick.
    pub fn schedule_tick(&self, delay: Duration) {
        self.set_timer(TICK_TIMER, delay);
    }

    /// Delivers `DesktopEvent::SaveDue` after `delay`, replacing any pending one.
    pub fn schedule_save(&self, delay: Duration) {
        self.set_timer(SAVE_TIMER, delay);
    }

    fn set_timer(&self, id: usize, delay: Duration) {
        let ms = delay.as_millis().clamp(10, u128::from(u32::MAX)) as u32;
        // SAFETY: our own window and timer ids.
        unsafe {
            SetTimer(Some(self.hwnd), id, ms, None);
        }
    }
}

impl Drop for DesktopClock {
    fn drop(&mut self) {
        // SAFETY: detach the handler before freeing it, so the window
        // procedure can't reach freed memory; then destroy the window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TICK_TIMER);
            let _ = KillTimer(Some(self.hwnd), SAVE_TIMER);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.handler));
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER {
        let event = match wparam.0 {
            TICK_TIMER => Some(DesktopEvent::Tick),
            SAVE_TIMER => Some(DesktopEvent::SaveDue),
            _ => None,
        };
        if let Some(event) = event {
            // SAFETY: timers are one-shot here: stop this one before handling,
            // the handler re-arms what it needs.
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            // SAFETY: GWLP_USERDATA is 0 or the live handler set in `create`.
            let handler = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Handler;
            if let Some(handler) = unsafe { handler.as_mut() }
                && !handler(event)
            {
                // SAFETY: re-arms our own timer.
                unsafe {
                    SetTimer(Some(hwnd), wparam.0, RETRY_MS, None);
                }
            }
            return LRESULT(0);
        }
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Effective DPI of the monitor containing most of `bounds`.
fn dpi_at(bounds: PixelRect) -> f32 {
    let rect = RECT {
        left: bounds.x,
        top: bounds.y,
        right: bounds.x + bounds.width,
        bottom: bounds.y + bounds.height,
    };
    let (mut x, mut y) = (96u32, 96u32);
    // SAFETY: local out-parameters.
    unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x as f32
}

/// The primary monitor's work area (excluding the taskbar) in screen pixels,
/// and its effective DPI.
pub fn primary_work_area() -> (PixelRect, f32) {
    // SAFETY: local out-parameters.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut x, mut y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let work = info.rcWork;
        (
            PixelRect {
                x: work.left,
                y: work.top,
                width: work.right - work.left,
                height: work.bottom - work.top,
            },
            x as f32,
        )
    }
}
