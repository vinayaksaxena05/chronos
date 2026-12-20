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

use std::cell::Cell;
use std::mem::size_of;
use std::time::Duration;

use ::windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_HIGHLIGHT, CreateFontW,
    DEFAULT_CHARSET, DT_CENTER, DT_WORDBREAK, DeleteObject, DrawTextW, EndPaint,
    EnumDisplayMonitors, FW_NORMAL, GetMonitorInfoW, GetSysColorBrush, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW,
    MonitorFromPoint, MonitorFromRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use ::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_REORDER, GW_HWNDPREV,
    GWLP_USERDATA, GetClientRect, GetParent, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HTCAPTION, IDC_SIZEALL, IsWindow, KillTimer, LWA_ALPHA, LoadCursorW,
    MONITORINFOF_PRIMARY, RegisterClassExW, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetCursor, SetForegroundWindow,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW,
    WINEVENT_OUTOFCONTEXT, WM_CLOSE, WM_EXITSIZEMOVE, WM_KEYDOWN, WM_MOVE, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCRBUTTONUP, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_CHILD,
    WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_VISIBLE,
};
use ::windows::core::{BOOL, w};

use super::super::{DesktopEvent, DesktopScene, PlatformError};
use super::desktop_host::DesktopHost;
use super::media_window::{self, MediaIndicator, MediaPanel};
use super::transparency::{Compositor, PANEL_COLLAPSE_SECONDS};

const TICK_TIMER: usize = 1;
const SAVE_TIMER: usize = 2;
/// On the reposition handle: the drag ended / repositioning is finished.
const DROP_TIMER: usize = 3;
const DONE_TIMER: usize = 4;
/// On the media window: the pointer rested on the indicator / left the region
/// a moment ago.
pub(super) const MEDIA_EXPAND_TIMER: usize = 5;
pub(super) const MEDIA_COLLAPSE_TIMER: usize = 6;
/// Opacity of the reposition handle, 0–255: the clock shows through it.
const HANDLE_ALPHA: u8 = 120;
/// The reposition handle closes itself after this long without a drag, so
/// a forgotten one never stays on top of everything.
const HANDLE_TIMEOUT_MS: u32 = 120_000;
/// Size of the handle's instructions, in points (scaled by the monitor's DPI).
const HINT_POINTS: f32 = 11.0;

/// The band of the reposition handle that holds its instructions, so they
/// never cover the clock: below the clock, or above it when there's no room
/// below (a clock docked at the bottom of the screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct HintStrip {
    height: i32,
    above: bool,
    /// Font height in pixels.
    font_px: i32,
}

impl HintStrip {
    fn new(dpi: f32, room_below: i32) -> Self {
        let font_px = (HINT_POINTS * dpi / 72.0).round() as i32;
        // Two lines plus a little padding.
        let height = font_px * 7 / 2;
        Self {
            height,
            above: room_below < height,
            font_px,
        }
    }

    /// The handle: the clock plus this strip.
    fn handle(self, clock: PixelRect) -> PixelRect {
        PixelRect {
            y: if self.above {
                clock.y - self.height
            } else {
                clock.y
            },
            height: clock.height + self.height,
            ..clock
        }
    }

    /// Where the clock goes when the handle's top-left is at `(x, y)`.
    fn clock_origin(self, x: i32, y: i32) -> (i32, i32) {
        (x, if self.above { y + self.height } else { y })
    }
}

thread_local! {
    /// The current handle's strip, for its window procedure (same thread).
    static HINT_STRIP: Cell<HintStrip> = const { Cell::new(HintStrip { height: 0, above: false, font_px: 0 }) };
}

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
    /// The reposition handle, while the user is moving the clock.
    overlay: Option<HWND>,
    /// Tells us when Explorer reorders the host's children (24H2+ layout
    /// only), so the clock can go back below the icon view.
    reorder_hook: Option<HWINEVENTHOOK>,
    /// The media indicator's window and what it shows, while shown.
    indicator: Option<(HWND, MediaIndicator)>,
    /// Set if the indicator couldn't be created, so it isn't retried (and
    /// logged) every second.
    indicator_failed: bool,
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
                overlay: None,
                reorder_hook: host
                    .below
                    .and_then(|below| watch_stacking(host.parent, hwnd, below)),
                indicator: None,
                indicator_failed: false,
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

    pub fn bounds(&self) -> PixelRect {
        self.bounds
    }

    /// Effective DPI of the monitor the clock is on.
    pub fn dpi(&self) -> f32 {
        dpi_at(self.bounds)
    }

    /// Shows the reposition handle over the clock: a tinted, draggable,
    /// temporarily topmost window. Dragging it reports `DesktopEvent::Moved`
    /// and `Dropped`; double-click, right-click, Enter or Esc report
    /// `RepositionDone`. The clock itself stays on the desktop layer.
    pub fn begin_reposition(&mut self) {
        if let Some(overlay) = self.overlay {
            // SAFETY: our own window.
            unsafe {
                let _ = SetForegroundWindow(overlay);
            }
            return;
        }
        let strip = HintStrip::new(self.dpi(), room_below(self.bounds));
        HINT_STRIP.set(strip);
        match create_overlay(strip.handle(self.bounds), self.handler) {
            Ok(overlay) => self.overlay = Some(overlay),
            Err(error) => log::warn!("couldn't show the reposition handle: {}", error.message()),
        }
    }

    /// Removes the reposition handle.
    pub fn end_reposition(&mut self) {
        if let Some(overlay) = self.overlay.take() {
            // SAFETY: detach the shared handler, then destroy our own window.
            unsafe {
                SetWindowLongPtrW(overlay, GWLP_USERDATA, 0);
                let _ = DestroyWindow(overlay);
            }
        }
    }

    pub fn is_repositioning(&self) -> bool {
        self.overlay.is_some()
    }

    /// Moves or resizes the clock (and the reposition handle, if shown).
    /// Returns whether anything changed.
    pub fn set_bounds(&mut self, bounds: PixelRect) -> bool {
        if let Some(overlay) = self.overlay {
            let mut current = RECT::default();
            // SAFETY: our own window; skipped while the user's drag already
            // put it there, so the drag isn't disturbed.
            unsafe {
                let handle = HINT_STRIP.get().handle(bounds);
                let _ = GetWindowRect(overlay, &mut current);
                if current != rect_of(handle) {
                    let _ = SetWindowPos(
                        overlay,
                        None,
                        handle.x,
                        handle.y,
                        handle.width,
                        handle.height,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
        }
        if bounds == self.bounds {
            return false;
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
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        };
        if let Err(error) = moved {
            log::warn!("couldn't move the desktop clock: {}", error.message());
        }
        self.bounds = bounds;
        true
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

    /// Where the last line of text (the date, or the time without a date) was
    /// drawn, in screen pixels; `None` before the first draw.
    pub fn text_line(&self) -> Option<PixelRect> {
        self.compositor.last_line().map(|line| PixelRect {
            x: self.bounds.x + line.x,
            y: self.bounds.y + line.y,
            ..line
        })
    }

    /// Shows, updates or (with `None`) removes the media indicator and its
    /// panel. Only what changed is redone: moving repositions the window,
    /// new content redraws, opening or closing animates.
    pub fn set_media_indicator(&mut self, wanted: Option<MediaIndicator>) {
        let current = self.indicator.as_ref().map(|(_, shown)| shown.clone());
        if wanted == current {
            return;
        }
        let Some(view) = wanted else {
            self.remove_indicator();
            return;
        };
        let hwnd = match self.indicator {
            Some((hwnd, _)) => hwnd,
            None if self.indicator_failed => return,
            None => match media_window::create(self.host.icons, self.handler as isize) {
                Ok(hwnd) => {
                    if let Err(error) = self.compositor.attach_media(hwnd) {
                        log::warn!("the media indicator can't be drawn: {}", error.message());
                        media_window::detach(hwnd);
                        // SAFETY: our own, just-created window.
                        let _ = unsafe { DestroyWindow(hwnd) };
                        self.indicator_failed = true;
                        return;
                    }
                    hwnd
                }
                Err(error) => {
                    log::warn!("couldn't create the media indicator: {}", error.message());
                    self.indicator_failed = true;
                    return;
                }
            },
        };
        let dpi = self.dpi();
        // The window covers both; its region decides what takes input.
        let window = union(view.bounds, view.panel_bounds);
        let indicator = relative(view.bounds, window);
        let panel = relative(view.panel_bounds, window);
        let moved = current.as_ref().is_none_or(|shown| {
            shown.bounds != view.bounds || shown.panel_bounds != view.panel_bounds
        });
        let toggled = current
            .as_ref()
            .is_none_or(|shown| shown.expanded != view.expanded);
        let failed = |what: &str, error: ::windows::core::Error| {
            log::warn!("{what} the media indicator failed: {}", error.message());
        };

        if moved {
            media_window::place(hwnd, window, self.host.icons_origin());
            if let Err(error) = self
                .compositor
                .set_media_offsets((indicator.left, indicator.top), (panel.left, panel.top))
            {
                failed("placing", error);
            }
        }
        let restyle = current.as_ref().is_none_or(|shown| {
            shown.bounds.width != view.bounds.width
                || shown.glyph_size != view.glyph_size
                || shown.rgba != view.rgba
        });
        if restyle
            && let Err(error) = self.compositor.draw_indicator(
                view.bounds.width as u32,
                dpi,
                view.glyph_size,
                view.rgba,
            )
        {
            failed("drawing", error);
        }
        let repaint = current.as_ref().is_none_or(|shown| {
            shown.panel != view.panel
                || shown.panel_bounds.width != view.panel_bounds.width
                || shown.panel_bounds.height != view.panel_bounds.height
        });
        // Same size, and nothing but the position moved: the slider row is enough.
        let progress_only = current.as_ref().is_some_and(|shown| {
            shown.panel_bounds.width == view.panel_bounds.width
                && shown.panel_bounds.height == view.panel_bounds.height
                && MediaPanel {
                    progress: view.panel.progress,
                    ..shown.panel.clone()
                } == view.panel
        });
        if repaint
            && let Err(error) = self.compositor.draw_panel(
                view.panel_bounds.width as u32,
                view.panel_bounds.height as u32,
                dpi,
                &view.panel,
                progress_only,
            )
        {
            failed("drawing the panel of", error);
        }
        if moved || toggled {
            // Closing: shrink the input area once the animation has played.
            let closing = toggled && !view.expanded && current.is_some();
            let shrink_after = if closing {
                (PANEL_COLLAPSE_SECONDS * 1000.0) as u32
            } else {
                0
            };
            media_window::set_shape(
                hwnd,
                indicator,
                view.expanded.then_some(panel),
                shrink_after,
            );
        }
        if toggled {
            let size = (
                view.panel_bounds.width as f32,
                view.panel_bounds.height as f32,
            );
            let upward = view.panel_bounds.y < view.bounds.y;
            let animate = current.is_some() && animations_enabled();
            if let Err(error) = self
                .compositor
                .show_panel(view.expanded, size, upward, animate)
            {
                failed("animating", error);
            }
        }
        self.indicator = Some((hwnd, view));
    }

    fn remove_indicator(&mut self) {
        if let Some((hwnd, _)) = self.indicator.take() {
            media_window::detach(hwnd);
            self.compositor.detach_media();
            // SAFETY: our own window.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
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
        if let Some(hook) = self.reorder_hook.take() {
            // SAFETY: our own hook; afterwards the callback can no longer run.
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
            // Only our own entry: on re-attach the new clock registers before
            // the old one is dropped.
            if STACKING
                .get()
                .is_some_and(|(_, clock, _)| clock == self.hwnd)
            {
                STACKING.set(None);
            }
        }
        self.end_reposition();
        self.remove_indicator();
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
    if msg == WM_TIMER && on_timer(hwnd, wparam.0) {
        return LRESULT(0);
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

thread_local! {
    /// (host, clock, sibling the clock belongs directly below) for the reorder
    /// hook, which runs on this thread from the message loop.
    static STACKING: Cell<Option<(HWND, HWND, HWND)>> = const { Cell::new(None) };
}

/// Explorer reorders the host's children at runtime: measured on build 26300,
/// changing the wallpaper puts the wallpaper `WorkerW` directly below the icon
/// view, above the clock, hiding it. Watches for reorders in Explorer's
/// process (an out-of-context event hook, delivered through our message loop:
/// no polling) and puts the clock back each time.
fn watch_stacking(host: HWND, clock: HWND, below: HWND) -> Option<HWINEVENTHOOK> {
    let mut pid = 0u32;
    // SAFETY: plain queries and hook registration; the hook is removed in
    // Drop before the windows it refers to are forgotten.
    unsafe {
        GetWindowThreadProcessId(host, Some(&mut pid));
        let hook = SetWinEventHook(
            EVENT_OBJECT_REORDER,
            EVENT_OBJECT_REORDER,
            None,
            Some(on_reorder),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.is_invalid() {
            log::warn!(
                "can't watch the desktop's window order; a wallpaper change may hide the clock"
            );
            return None;
        }
        STACKING.set(Some((host, clock, below)));
        Some(hook)
    }
}

unsafe extern "system" fn on_reorder(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let Some((host, clock, below)) = STACKING.get() else {
        return;
    };
    if hwnd != host {
        return;
    }
    // SAFETY: queries and a Z-order change on our own window.
    unsafe {
        if GetWindow(clock, GW_HWNDPREV).is_ok_and(|above| above == below) {
            return;
        }
        log::info!("the desktop was reordered; putting the clock back below the icons");
        let _ = SetWindowPos(
            clock,
            Some(below),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
}

/// Turns one of our one-shot timers into its event. Returns false for timers
/// that aren't ours.
pub(super) fn on_timer(hwnd: HWND, id: usize) -> bool {
    let event = match id {
        TICK_TIMER => DesktopEvent::Tick,
        SAVE_TIMER => DesktopEvent::SaveDue,
        DROP_TIMER => DesktopEvent::Dropped,
        DONE_TIMER => DesktopEvent::RepositionDone,
        MEDIA_EXPAND_TIMER => DesktopEvent::MediaExpand,
        MEDIA_COLLAPSE_TIMER => DesktopEvent::MediaCollapse,
        _ => return false,
    };
    // SAFETY: timers are one-shot here: stop this one before handling, the
    // handler re-arms what it needs. If it was busy, retry shortly.
    unsafe {
        let _ = KillTimer(Some(hwnd), id);
        if !deliver(hwnd, event) {
            SetTimer(Some(hwnd), id, RETRY_MS, None);
        }
    }
    true
}

/// Hands `event` to the handler stored on `hwnd`; false if it was busy.
///
/// # Safety
/// `hwnd`'s GWLP_USERDATA must be 0 or a live `*mut Handler`.
pub(super) unsafe fn deliver(hwnd: HWND, event: DesktopEvent) -> bool {
    // SAFETY: see above; set in `create` / `create_overlay`, cleared before
    // the handler is freed.
    let handler = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Handler;
    match unsafe { handler.as_mut() } {
        Some(handler) => handler(event),
        None => true,
    }
}

/// Creates the reposition handle at `bounds`, sharing the clock's handler.
fn create_overlay(bounds: PixelRect, handler: *mut Handler) -> ::windows::core::Result<HWND> {
    // SAFETY: standard window creation; the handler outlives the window
    // (`end_reposition` runs before it's freed).
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance.into(),
            // A system brush: owned by Windows, never freed by us.
            hbrBackground: GetSysColorBrush(COLOR_HIGHLIGHT),
            lpszClassName: w!("ChronosRepositionHandle"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("ChronosRepositionHandle"),
            w!("Move Chronos"),
            WS_POPUP | WS_VISIBLE,
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        if let Err(error) = SetLayeredWindowAttributes(hwnd, COLORREF(0), HANDLE_ALPHA, LWA_ALPHA) {
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, handler as isize);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(Some(hwnd), DONE_TIMER, HANDLE_TIMEOUT_MS, None);
        Ok(hwnd)
    }
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Drop and done are deferred to timers so they can be retried if the
    // controller is busy (the drag's own messages can't be).
    let defer = |id| {
        // SAFETY: our own window.
        unsafe { SetTimer(Some(hwnd), id, 1, None) };
        LRESULT(0)
    };
    match msg {
        // The whole handle is a title bar: Windows runs the drag natively.
        WM_NCHITTEST => return LRESULT(HTCAPTION as isize),
        WM_SETCURSOR => {
            // SAFETY: a system cursor.
            unsafe {
                let _ = SetCursor(LoadCursorW(None, IDC_SIZEALL).ok());
            }
            return LRESULT(1);
        }
        WM_MOVE => {
            let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let (x, y) = HINT_STRIP.get().clock_origin(x, y);
            // SAFETY: GWLP_USERDATA as set by `create_overlay`. A busy
            // controller misses this move; the next one or the drop catches up.
            unsafe { deliver(hwnd, DesktopEvent::Moved { x, y }) };
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            // SAFETY: our own window; restarts the inactivity timeout.
            unsafe { SetTimer(Some(hwnd), DONE_TIMER, HANDLE_TIMEOUT_MS, None) };
            return defer(DROP_TIMER);
        }
        // WM_CLOSE: e.g. `taskkill` without /F; finish cleanly instead of letting
        // DefWindowProc destroy the handle behind the controller's back.
        WM_NCLBUTTONDBLCLK | WM_NCRBUTTONUP | WM_CLOSE => return defer(DONE_TIMER),
        WM_KEYDOWN if [VK_ESCAPE.0, VK_RETURN.0].contains(&(wparam.0 as u16)) => {
            return defer(DONE_TIMER);
        }
        WM_TIMER if on_timer(hwnd, wparam.0) => return LRESULT(0),
        WM_PAINT => {
            paint_hint(hwnd);
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Pixels between the bottom of `bounds` and the bottom of its monitor's work area.
fn room_below(bounds: PixelRect) -> i32 {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: local out-parameter.
    unsafe {
        let monitor = MonitorFromRect(&rect_of(bounds), MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork.bottom - (bounds.y + bounds.height)
}

/// Draws the handle's instructions in its strip, clear of the clock.
fn paint_hint(hwnd: HWND) {
    let strip = HINT_STRIP.get();
    let mut text: Vec<u16> = "Drag to move the clock\nDouble-click or press Esc when done"
        .encode_utf16()
        .collect();
    // SAFETY: standard WM_PAINT handling on our own window; the font is
    // deselected and deleted before returning.
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut paint);
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        if strip.above {
            area.bottom = area.top + strip.height;
        } else {
            area.top = area.bottom - strip.height;
        }
        area.top += strip.font_px / 4;
        let font = CreateFontW(
            -strip.font_px,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let previous = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(0x00FF_FFFF));
        DrawTextW(hdc, &mut text, &mut area, DT_CENTER | DT_WORDBREAK);
        SelectObject(hdc, previous);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(hwnd, &paint);
    }
}

/// The smallest rectangle holding both.
fn union(a: PixelRect, b: PixelRect) -> PixelRect {
    let (left, top) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.width).max(b.x + b.width);
    let bottom = (a.y + a.height).max(b.y + b.height);
    PixelRect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

/// `inner` in the coordinates of `outer`'s top-left.
fn relative(inner: PixelRect, outer: PixelRect) -> RECT {
    RECT {
        left: inner.x - outer.x,
        top: inner.y - outer.y,
        right: inner.x - outer.x + inner.width,
        bottom: inner.y - outer.y + inner.height,
    }
}

/// Windows' "Animation effects" setting (Settings → Accessibility → Visual
/// effects); true if it can't be read.
fn animations_enabled() -> bool {
    let mut enabled = BOOL(1);
    // SAFETY: a local out-parameter of the documented type.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || enabled.as_bool()
}

fn rect_of(bounds: PixelRect) -> RECT {
    RECT {
        left: bounds.x,
        top: bounds.y,
        right: bounds.x + bounds.width,
        bottom: bounds.y + bounds.height,
    }
}

/// Effective DPI of the monitor containing most of `bounds`.
fn dpi_at(bounds: PixelRect) -> f32 {
    let rect = rect_of(bounds);
    let (mut x, mut y) = (96u32, 96u32);
    // SAFETY: local out-parameters.
    unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x as f32
}

/// A connected monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// Windows device name, e.g. `\\.\DISPLAY1`; stable while the monitor
    /// stays on the same output.
    pub name: String,
    /// The work area (the screen minus the taskbar and docked toolbars), in
    /// screen pixels.
    pub work: PixelRect,
    /// Effective DPI (96 = 100% scaling).
    pub dpi: f32,
    pub primary: bool,
}

/// Every connected monitor, the primary one first. If enumeration fails, the
/// primary monitor is looked up directly; empty only if that fails too.
pub fn monitors() -> Vec<Monitor> {
    let mut found: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only runs during this call and receives a pointer
    // to `found`, which outlives it.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut found as *mut Vec<Monitor> as isize),
        );
    }
    if found.is_empty() {
        // SAFETY: MONITOR_DEFAULTTOPRIMARY always returns a monitor.
        let primary = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        found.extend(describe(primary));
    }
    found.sort_by_key(|monitor| !monitor.primary);
    found
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    found: LPARAM,
) -> BOOL {
    // SAFETY: `found` is the `Vec` passed by `monitors`.
    let found = unsafe { &mut *(found.0 as *mut Vec<Monitor>) };
    found.extend(describe(monitor));
    BOOL(1)
}

fn describe(monitor: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut x, mut y) = (96u32, 96u32);
    // SAFETY: local out-parameters; MONITORINFOEXW starts with MONITORINFO.
    unsafe {
        if !GetMonitorInfoW(monitor, &mut info.monitorInfo as *mut MONITORINFO).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    let work = info.monitorInfo.rcWork;
    let name_len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    Some(Monitor {
        name: String::from_utf16_lossy(&info.szDevice[..name_len]),
        work: PixelRect {
            x: work.left,
            y: work.top,
            width: work.right - work.left,
            height: work.bottom - work.top,
        },
        dpi: x as f32,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: PixelRect = PixelRect {
        x: 100,
        y: 200,
        width: 560,
        height: 193,
    };

    #[test]
    fn hint_strip_goes_below_the_clock_when_there_is_room() {
        let strip = HintStrip::new(168.0, 500); // 175% scaling
        assert_eq!(strip.font_px, 26);
        assert_eq!(strip.height, 91);
        assert!(!strip.above);
        let handle = strip.handle(CLOCK);
        assert_eq!(
            (handle.x, handle.y, handle.width, handle.height),
            (100, 200, 560, 284)
        );
        // Dragging the handle moves the clock's top-left with it.
        assert_eq!(strip.clock_origin(150, 260), (150, 260));
    }

    #[test]
    fn hint_strip_goes_above_a_clock_docked_at_the_bottom() {
        let strip = HintStrip::new(96.0, 40);
        assert!(strip.above);
        let handle = strip.handle(CLOCK);
        assert_eq!(handle.y, 200 - strip.height);
        assert_eq!(handle.height, 193 + strip.height);
        // The handle's top-left sits a strip above the clock's.
        assert_eq!(strip.clock_origin(handle.x, handle.y), (100, 200));
    }
}
