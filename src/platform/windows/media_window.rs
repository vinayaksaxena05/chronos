//! The media indicator's window. Unlike the clock (a disabled window *below*
//! the desktop icon view, so it never gets input), this is a child of the
//! window holding the icon view, placed *above* it, so it can receive hover
//! and clicks. Clicks outside its region still reach the desktop. Both were
//! measured with `examples/media_probe.rs` (docs/media-integration.md §3).
//!
//! The window always covers the indicator and the panel; its *region* (the
//! part that takes input) is the indicator alone while collapsed and both
//! while expanded. Hovering the indicator asks for expansion; leaving the
//! whole region starts a short collapse delay, cancelled if the pointer comes
//! back. Expand and collapse requests go to the controller as
//! `DesktopEvent`s through the clock's handler, which draws and animates.
//!
//! Content is drawn by the clock's `Compositor`, with the same devices.

use std::cell::Cell;
use std::mem::size_of;
use std::sync::Arc;
use std::time::Duration;

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, ScreenToClient, SetWindowRgn,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GWLP_USERDATA, HWND_TOP, IDC_ARROW, KillTimer, LoadCursorW,
    MA_NOACTIVATE, RegisterClassExW, SWP_NOACTIVATE, SetTimer, SetWindowLongPtrW, SetWindowPos,
    WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_TIMER, WNDCLASSEXW, WS_CHILD, WS_EX_NOACTIVATE, WS_VISIBLE,
};
use ::windows::core::{Result, w};

use chronos::media::Artwork;

use super::super::DesktopEvent;
use super::desktop_window::{
    MEDIA_COLLAPSE_TIMER, MEDIA_EXPAND_TIMER, PixelRect, deliver, on_timer,
};
use super::media_panel::{self, Hit};

// From WinUser.h; the `windows` crate files them under UI::Controls, a
// feature this app doesn't otherwise need.
const WM_MOUSEHOVER: u32 = 0x02A1;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// How long the pointer rests on the indicator before the panel opens.
const HOVER_MS: u32 = 150;
/// How long after the pointer leaves before the panel closes, so a brief
/// slip outside doesn't close it.
const COLLAPSE_DELAY_MS: u32 = 400;
/// Shrinks the region back to the indicator once the collapse animation ends.
const REGION_TIMER: usize = 7;

thread_local! {
    /// Whether `TrackMouseEvent` is armed for the current visit.
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    /// The indicator's rectangle in window coordinates: the region while
    /// collapsed.
    static COLLAPSED_REGION: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    /// The panel's rectangle in window coordinates, while it takes input.
    static PANEL_REGION: Cell<Option<RECT>> = const { Cell::new(None) };
    /// The button pressed and not yet released: a click needs both on it.
    static PRESSED: Cell<Option<Hit>> = const { Cell::new(None) };
    /// Wheel movement not yet turned into a switch (touchpads send small steps).
    static WHEEL: Cell<i32> = const { Cell::new(0) };
    /// While the slider is dragged: the last fraction sent.
    static SEEKING: Cell<Option<f32>> = const { Cell::new(None) };
}

/// What the media indicator and its panel show, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaIndicator {
    /// The indicator, in screen pixels.
    pub bounds: PixelRect,
    /// The glyph's size in DIPs.
    pub glyph_size: f32,
    /// Straight (not premultiplied) RGBA, 0.0–1.0.
    pub rgba: [f32; 4],
    /// The expanded panel, in screen pixels.
    pub panel_bounds: PixelRect,
    pub panel: MediaPanel,
    pub expanded: bool,
}

/// The expanded panel's content and style.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaPanel {
    pub title: String,
    pub artist: Option<String>,
    /// The source application's name.
    pub app: String,
    /// Position and duration, when both are known.
    pub progress: Option<(Duration, Duration)>,
    /// The track's artwork; a placeholder tile when `None`.
    pub artwork: Option<Arc<Artwork>>,
    pub playing: bool,
    /// Which of previous, play/pause and next the app allows now.
    pub buttons: [bool; 3],
    /// Whether the app allows seeking: the slider shows its dot.
    pub seekable: bool,
    /// Which player this is and how many there are (1-based), when more
    /// than one: the arrows to switch show.
    pub switcher: Option<(usize, usize)>,
    /// Font family and weight for the panel's text (the date's).
    pub family: String,
    pub weight: u16,
    /// Title and controls (the time's colour).
    pub text_rgba: [f32; 4],
    /// Artist and app name (the date's colour).
    pub secondary_rgba: [f32; 4],
    pub background_rgba: [f32; 4],
    /// Size multiplier: 1.0 with the default 18-pt date and scale 1.
    pub scale: f32,
}

/// Creates the indicator's window as a child of `owner` (the window holding
/// the icon view), delivering expand/collapse requests to `handler` (the
/// clock's, stored the same way). It's placed by `place`.
pub(super) fn create(owner: HWND, handler: isize) -> Result<HWND> {
    // SAFETY: standard window creation; the class is registered once
    // (re-registering fails harmlessly). The handler outlives the window:
    // `DesktopClock` destroys this window before freeing it.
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
        let hwnd = CreateWindowExW(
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
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, handler);
        TRACKING.set(false);
        Ok(hwnd)
    }
}

/// Moves the window to `bounds` (screen pixels), on top of its siblings, so
/// above the icon view. `owner_origin` is the owner's top-left on screen.
pub(super) fn place(hwnd: HWND, bounds: PixelRect, owner_origin: (i32, i32)) {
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

/// Sets which part of the window takes input (window coordinates): the
/// indicator, plus the panel when given. Shrinking waits `shrink_after_ms`,
/// so the collapse animation isn't cut off by the region.
pub(super) fn set_shape(hwnd: HWND, indicator: RECT, panel: Option<RECT>, shrink_after_ms: u32) {
    COLLAPSED_REGION.set(indicator);
    PANEL_REGION.set(panel);
    // SAFETY: our own window and timer id.
    unsafe {
        let _ = KillTimer(Some(hwnd), REGION_TIMER);
        match panel {
            Some(panel) => apply_region(hwnd, &[indicator, panel]),
            None if shrink_after_ms > 0 => {
                SetTimer(Some(hwnd), REGION_TIMER, shrink_after_ms, None);
            }
            None => apply_region(hwnd, &[indicator]),
        }
    }
}

/// Clears what `create` stored, before the window is destroyed.
pub(super) fn detach(hwnd: HWND) {
    // SAFETY: our own window and timer ids.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        for id in [MEDIA_EXPAND_TIMER, MEDIA_COLLAPSE_TIMER, REGION_TIMER] {
            let _ = KillTimer(Some(hwnd), id);
        }
    }
}

unsafe fn apply_region(hwnd: HWND, rects: &[RECT]) {
    // SAFETY: regions are created here; the combined one is owned by the
    // window after SetWindowRgn, the others are deleted.
    unsafe {
        let Some(first) = rects.first() else {
            return;
        };
        let region = CreateRectRgn(first.left, first.top, first.right, first.bottom);
        for rect in &rects[1..] {
            let part = CreateRectRgn(rect.left, rect.top, rect.right, rect.bottom);
            CombineRgn(Some(region), Some(region), Some(part), RGN_OR);
            let _ = DeleteObject(part.into());
        }
        SetWindowRgn(hwnd, Some(region), true);
    }
}

/// A mouse message's position, in window coordinates.
fn point(lparam: LPARAM) -> (i32, i32) {
    // Signed 16-bit halves: negative left of or above the window (captured).
    let word = |shift: u32| i32::from((lparam.0 >> shift) as u16 as i16);
    (word(0), word(16))
}

/// `point` in the panel's layout (DIPs at scale 1.0 from its top-left), or
/// `None` while the panel is closed.
fn on_panel((x, y): (i32, i32)) -> Option<(f32, f32)> {
    let panel = PANEL_REGION.get()?;
    let k = (panel.right - panel.left) as f32 / media_panel::SIZE.0;
    (k > 0.0).then(|| ((x - panel.left) as f32 / k, (y - panel.top) as f32 / k))
}

fn contains(rect: RECT, (x, y): (i32, i32)) -> bool {
    (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
}

/// Moves the slider to `x` (panel layout), when that changes the fraction.
fn seek(hwnd: HWND, x: f32) {
    let fraction = media_panel::slider_fraction(x);
    if SEEKING.replace(Some(fraction)) != Some(fraction) {
        send(
            hwnd,
            DesktopEvent::MediaSeek {
                fraction,
                done: false,
            },
        );
    }
}

fn send(hwnd: HWND, event: DesktopEvent) {
    // SAFETY: GWLP_USERDATA is the clock's handler (set in `create`) or 0
    // (after `detach`).
    if !unsafe { deliver(hwnd, event) } {
        log::debug!("dropped {event:?}: the clock was busy");
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Clicking never takes focus from the app in front.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // Dragging the slider: the pointer is captured, so this arrives even
        // outside the window.
        WM_MOUSEMOVE if SEEKING.get().is_some() => {
            if let Some((x, _)) = on_panel(point(lparam)) {
                seek(hwnd, x);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            PRESSED.set(None);
            let target = on_panel(point(lparam))
                .and_then(|(x, y)| media_panel::hit(x, y).map(|hit| (x, hit)));
            match target {
                Some((x, Hit::Slider)) => {
                    // SAFETY: our own window, during its button press.
                    unsafe { SetCapture(hwnd) };
                    seek(hwnd, x);
                }
                Some((_, pressed)) => PRESSED.set(Some(pressed)),
                None => {}
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let at = point(lparam);
            if let Some(last) = SEEKING.take() {
                let fraction = on_panel(at).map_or(last, |(x, _)| media_panel::slider_fraction(x));
                // SAFETY: releases our own capture; SEEKING is already clear,
                // so WM_CAPTURECHANGED does nothing more.
                let _ = unsafe { ReleaseCapture() };
                send(
                    hwnd,
                    DesktopEvent::MediaSeek {
                        fraction,
                        done: true,
                    },
                );
                // Let go outside: no later mouse message will notice, so
                // start closing here. Inside, the next move re-arms tracking.
                TRACKING.set(false);
                let panel = PANEL_REGION.get();
                if !contains(COLLAPSED_REGION.get(), at) && !panel.is_some_and(|p| contains(p, at))
                {
                    // SAFETY: our own window and timer id.
                    unsafe { SetTimer(Some(hwnd), MEDIA_COLLAPSE_TIMER, COLLAPSE_DELAY_MS, None) };
                }
            } else if let Some(pressed) = PRESSED.take() {
                let over = on_panel(at).and_then(|(x, y)| media_panel::hit(x, y));
                match pressed {
                    _ if over != Some(pressed) => {}
                    Hit::Button(button) => send(hwnd, DesktopEvent::MediaButton(button)),
                    Hit::Switch(step) => send(hwnd, DesktopEvent::MediaSwitch(step)),
                    Hit::Slider => {}
                }
            }
            return LRESULT(0);
        }
        // The wheel over the open panel switches players: up goes back, down on.
        WM_MOUSEWHEEL => {
            let (x, y) = point(lparam);
            let mut at = POINT { x, y };
            // SAFETY: our own window; the wheel reports screen coordinates.
            let _ = unsafe { ScreenToClient(hwnd, &mut at) };
            if on_panel((at.x, at.y)).is_some() {
                let total = WHEEL.get() + i32::from((wparam.0 >> 16) as u16 as i16);
                // One player per notch (120); a touchpad's small steps add up.
                WHEEL.set(total % 120);
                if total / 120 != 0 {
                    send(hwnd, DesktopEvent::MediaSwitch(-(total / 120)));
                }
                return LRESULT(0);
            }
        }
        // Capture taken away mid-drag (another window, Alt+Tab): finish there.
        WM_CAPTURECHANGED => {
            if let Some(fraction) = SEEKING.take() {
                send(
                    hwnd,
                    DesktopEvent::MediaSeek {
                        fraction,
                        done: true,
                    },
                );
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE if !TRACKING.get() => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_HOVER | TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: HOVER_MS,
            };
            // SAFETY: a valid TRACKMOUSEEVENT for our own window; our timer.
            unsafe {
                TRACKING.set(TrackMouseEvent(&mut track).is_ok());
                let _ = KillTimer(Some(hwnd), MEDIA_COLLAPSE_TIMER);
            }
        }
        // Deferred to timers, so a busy controller gets the request again.
        WM_MOUSEHOVER => {
            // SAFETY: our own window and timer id.
            unsafe { SetTimer(Some(hwnd), MEDIA_EXPAND_TIMER, 1, None) };
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            TRACKING.set(false);
            // Never close under a drag; letting go decides.
            if SEEKING.get().is_none() {
                // SAFETY: our own window and timer id.
                unsafe { SetTimer(Some(hwnd), MEDIA_COLLAPSE_TIMER, COLLAPSE_DELAY_MS, None) };
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == REGION_TIMER => {
            // SAFETY: our own window and timer id.
            unsafe {
                let _ = KillTimer(Some(hwnd), REGION_TIMER);
                apply_region(hwnd, &[COLLAPSED_REGION.get()]);
            }
            return LRESULT(0);
        }
        WM_TIMER if on_timer(hwnd, wparam.0) => return LRESULT(0),
        _ => {}
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
