//! Chronos Media, Phase 1 probe (docs/media-integration.md §3): can an
//! interactive window live on the desktop layer, above the icons, and take
//! hover and clicks only inside its own shape?
//!
//! Creates a DirectComposition child of the desktop host, placed *above* the
//! icon view (`SHELLDLL_DefView`), with a window region:
//!
//! - red square: the "indicator" (the region while collapsed);
//! - blue panel below it: added to the region on hover, removed 400 ms after
//!   the pointer leaves;
//! - yellow square in the panel: clicking it stalls this probe's thread for
//!   5 s, to see whether the desktop freezes meanwhile;
//! - faint grey everywhere else: shows whether the region clips what
//!   DirectComposition draws.
//!
//! Every input message, the foreground window and the window's stacking are
//! logged with timestamps. Runs for the given seconds (default 300), then
//! removes itself. Nothing else is changed.
//!
//! ```powershell
//! cargo run --release --example media_probe -- 300 > media_probe.log
//! ```

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe {
    use std::cell::Cell;
    use std::mem::size_of;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
        ID3D11Device, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::DirectComposition::{
        DCompositionCreateDevice, IDCompositionDevice, IDCompositionSurface, IDCompositionTarget,
        IDCompositionVisual,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    };
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
        FindWindowExW, FindWindowW, GW_HWNDNEXT, GetClassNameW, GetForegroundWindow, GetMessageW,
        GetParent, GetSystemMetrics, GetWindow, GetWindowRect, HWND_TOP, IDC_HAND, IsWindow,
        KillTimer, LoadCursorW, MA_NOACTIVATE, MSG, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN,
        SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageTimeoutW, SetTimer,
        SetWindowPos, TranslateMessage, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
        WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_CHILD,
        WS_EX_NOACTIVATE, WS_VISIBLE,
    };
    use windows::core::{BOOL, Interface, PCWSTR, w};

    const W: i32 = 420;
    const H: i32 = 320;
    const INDICATOR: i32 = 48;
    const PANEL_TOP: i32 = 56;
    const STALL: i32 = 80;
    const COLLAPSE_TIMER: usize = 1;
    const COLLAPSE_MS: u32 = 400;
    const HOVER_MS: u32 = 150;
    // From WinUser.h; the `windows` crate files them under UI::Controls, a feature
    // this app doesn't otherwise need.
    const WM_MOUSEHOVER: u32 = 0x02A1;
    const WM_MOUSELEAVE: u32 = 0x02A3;

    static START: OnceLock<Instant> = OnceLock::new();

    thread_local! {
        static TRACKING: Cell<bool> = const { Cell::new(false) };
        static EXPANDED: Cell<bool> = const { Cell::new(false) };
        static HIT_TESTS: Cell<u32> = const { Cell::new(0) };
    }

    fn log(text: impl std::fmt::Display) {
        let elapsed = START.get_or_init(Instant::now).elapsed().as_secs_f32();
        println!("[{elapsed:7.2}s] {text}");
    }

    pub fn main() {
        START.get_or_init(Instant::now);
        let seconds: u64 = std::env::args()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);
        // SAFETY: plain Win32 calls on this thread; every handle is ours or a
        // lookup result checked before use.
        unsafe { run(seconds) }
    }

    unsafe fn run(seconds: u64) {
        let Some((parent, defview, layout)) = (unsafe { find_host() }) else {
            log("RESULT: no desktop host found");
            return;
        };
        log(format!(
            "layout: {layout}; parent {:?} ({}); icon view {:?}",
            parent.0,
            class_of(parent),
            defview.0
        ));

        unsafe {
            let instance = GetModuleHandleW(None).expect("module handle");
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
                lpszClassName: w!("ChronosMediaProbe"),
                ..Default::default()
            });

            // Centre of the primary screen, in the host's client coordinates.
            let mut host = RECT::default();
            let _ = GetWindowRect(parent, &mut host);
            let screen_x = GetSystemMetrics(SM_CXSCREEN) / 2 - W / 2;
            let screen_y = GetSystemMetrics(SM_CYSCREEN) / 2 - H / 2;
            let hwnd = match CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("ChronosMediaProbe"),
                w!("Chronos media probe"),
                WS_CHILD | WS_VISIBLE,
                screen_x - host.left,
                screen_y - host.top,
                W,
                H,
                Some(parent),
                None,
                Some(instance.into()),
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    log(format!("RESULT: creating the child failed: {error}"));
                    return;
                }
            };
            let placed = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
            log(format!(
                "window {:?} at screen ({screen_x}, {screen_y}), {W}x{H}; moved to top of the host: {placed:?}",
                hwnd.0
            ));
            set_region(hwnd, false);
            let _composition = match compose(hwnd) {
                Ok(composition) => {
                    log("DirectComposition content committed");
                    Some(composition)
                }
                Err(error) => {
                    log(format!("DirectComposition failed: {error}"));
                    None
                }
            };

            // Thread timers (not window timers), so the probe notices if
            // Explorer takes the window away.
            let watch = SetTimer(None, 0, 1000, None);
            let end = SetTimer(None, 0, (seconds * 1000) as u32, None);
            log(format!(
                "READY for {seconds} s. Hover the red square, then follow the test steps."
            ));

            let mut above = None;
            let mut foreground = String::new();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.hwnd.is_invalid() && msg.message == WM_TIMER {
                    if msg.wParam.0 == end {
                        log("time is up");
                        break;
                    }
                    if msg.wParam.0 == watch {
                        if !IsWindow(Some(hwnd)).as_bool() {
                            log("RESULT: the window is gone (Explorer restarted?)");
                            break;
                        }
                        let now_above = is_above(hwnd, defview);
                        if above != Some(now_above) {
                            log(format!(
                                "stacking: {} the icon view; parent still the host: {}",
                                if now_above { "ABOVE" } else { "BELOW" },
                                GetParent(hwnd).is_ok_and(|p| p == parent)
                            ));
                            above = Some(now_above);
                        }
                        let now = describe(GetForegroundWindow());
                        if now != foreground {
                            log(format!("foreground window: {now}"));
                            foreground = now;
                        }
                        let hits = HIT_TESTS.replace(0);
                        if hits > 0 {
                            log(format!("hit-tests in the last second: {hits}"));
                        }
                        continue;
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(hwnd);
            log("probe window removed");
        }
    }

    /// The host and the icon view: Progman on the 24H2+ layout, the top-level
    /// `WorkerW` that holds the icons on the classic layout.
    unsafe fn find_host() -> Option<(HWND, HWND, &'static str)> {
        unsafe {
            let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
            let mut result = 0usize;
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );
            let mut owners: Vec<HWND> = Vec::new();
            let _ = EnumWindows(
                Some(collect),
                LPARAM(&mut owners as *mut Vec<HWND> as isize),
            );
            for owner in owners {
                if let Ok(defview) =
                    FindWindowExW(Some(owner), None, w!("SHELLDLL_DefView"), PCWSTR::null())
                {
                    let layout = if owner == progman {
                        "24H2+ (child of Progman, above SHELLDLL_DefView)"
                    } else {
                        "classic (child of the icon WorkerW, above SHELLDLL_DefView)"
                    };
                    return Some((owner, defview, layout));
                }
            }
            None
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the Vec passed by `find_host`, alive for the call.
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        BOOL(1)
    }

    /// Whether `defview` comes after `hwnd` among their siblings, i.e. is below it.
    unsafe fn is_above(hwnd: HWND, defview: HWND) -> bool {
        let mut next = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
        while let Ok(sibling) = next {
            if sibling == defview {
                return true;
            }
            next = unsafe { GetWindow(sibling, GW_HWNDNEXT) };
        }
        false
    }

    unsafe fn set_region(hwnd: HWND, expanded: bool) {
        let bottom = if expanded { H } else { INDICATOR };
        let right = if expanded { W } else { INDICATOR };
        // The region belongs to the window after SetWindowRgn; not deleted here.
        unsafe {
            let region = CreateRectRgn(0, 0, right, bottom);
            SetWindowRgn(hwnd, Some(region), true);
        }
        EXPANDED.set(expanded);
    }

    fn zone(lparam: LPARAM) -> &'static str {
        let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
        if x < INDICATOR && y < INDICATOR {
            "red indicator"
        } else if x >= W - STALL && y >= H - STALL {
            "yellow stall square"
        } else if y >= PANEL_TOP {
            "blue panel"
        } else {
            "grey area (outside the shapes)"
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_NCHITTEST => {
                HIT_TESTS.set(HIT_TESTS.get() + 1);
            }
            WM_MOUSEACTIVATE => {
                log("WM_MOUSEACTIVATE: answered MA_NOACTIVATE");
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_MOUSEMOVE if !TRACKING.get() => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_HOVER | TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: HOVER_MS,
                };
                // SAFETY: a valid TRACKMOUSEEVENT for our own window.
                let tracked = unsafe { TrackMouseEvent(&mut track) };
                TRACKING.set(true);
                // SAFETY: our own window and timer id.
                unsafe {
                    let _ = KillTimer(Some(hwnd), COLLAPSE_TIMER);
                }
                log(format!(
                    "pointer entered over {}; tracking: {tracked:?}",
                    zone(lparam)
                ));
            }
            WM_MOUSEHOVER => {
                log(format!("WM_MOUSEHOVER over {}", zone(lparam)));
                if !EXPANDED.get() {
                    // SAFETY: our own window.
                    unsafe { set_region(hwnd, true) };
                    log("EXPANDED: region now covers the panel");
                }
            }
            WM_MOUSELEAVE => {
                TRACKING.set(false);
                log("WM_MOUSELEAVE");
                if EXPANDED.get() {
                    // SAFETY: our own window and timer id.
                    unsafe { SetTimer(Some(hwnd), COLLAPSE_TIMER, COLLAPSE_MS, None) };
                }
            }
            WM_TIMER if wparam.0 == COLLAPSE_TIMER => {
                // SAFETY: our own window and timer id.
                unsafe {
                    let _ = KillTimer(Some(hwnd), COLLAPSE_TIMER);
                    set_region(hwnd, false);
                }
                log("COLLAPSED: region back to the red square");
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                // SAFETY: a plain query.
                let foreground = describe(unsafe { GetForegroundWindow() });
                log(format!(
                    "left button DOWN on {}; foreground: {foreground}",
                    zone(lparam)
                ));
            }
            WM_LBUTTONUP => {
                let place = zone(lparam);
                log(format!("left button UP on {place}"));
                if place == "yellow stall square" {
                    log("STALLING this thread for 5 s: try the desktop now");
                    std::thread::sleep(Duration::from_secs(5));
                    log("stall over");
                }
            }
            WM_RBUTTONUP => {
                log(format!(
                    "right button UP on {} (handled by the probe)",
                    zone(lparam)
                ));
                return LRESULT(0);
            }
            _ => {}
        }
        // SAFETY: default handling for everything else.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn class_of(hwnd: HWND) -> String {
        let mut buffer = [0u16; 128];
        // SAFETY: a fixed local buffer.
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) }.max(0) as usize;
        String::from_utf16_lossy(&buffer[..len])
    }

    /// The window's class only: enough to tell the desktop from an app, without
    /// logging what the user has open.
    fn describe(hwnd: HWND) -> String {
        if hwnd.is_invalid() {
            return "(none)".to_owned();
        }
        class_of(hwnd)
    }

    /// Keeps the DirectComposition objects alive.
    struct Composition {
        _device: IDCompositionDevice,
        _target: IDCompositionTarget,
        _visual: IDCompositionVisual,
        _surface: IDCompositionSurface,
    }

    /// Premultiplied BGRA: red indicator, blue panel with a yellow corner,
    /// faint grey elsewhere.
    fn pixels() -> Vec<u8> {
        let mut out = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let px: [u8; 4] = if x < INDICATOR && y < INDICATOR {
                    [0, 0, 255, 255]
                } else if x >= W - STALL && y >= H - STALL {
                    [0, 200, 255, 255]
                } else if y >= PANEL_TOP {
                    [170, 77, 34, 217]
                } else {
                    [26, 26, 26, 51]
                };
                out.extend_from_slice(&px);
            }
        }
        out
    }

    unsafe fn compose(hwnd: HWND) -> windows::core::Result<Composition> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.ok_or_else(windows::core::Error::empty)?;
            let context = device.GetImmediateContext()?;
            let dxgi: IDXGIDevice = device.cast()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            let surface = composition.CreateSurface(
                W as u32,
                H as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            let mut offset = POINT::default();
            let texture: ID3D11Texture2D = surface.BeginDraw(None, &mut offset)?;
            let area = D3D11_BOX {
                left: offset.x as u32,
                top: offset.y as u32,
                front: 0,
                right: (offset.x + W) as u32,
                bottom: (offset.y + H) as u32,
                back: 1,
            };
            let content = pixels();
            context.UpdateSubresource(
                &texture,
                0,
                Some(&area),
                content.as_ptr().cast(),
                (W * 4) as u32,
                0,
            );
            surface.EndDraw()?;
            visual.SetContent(&surface)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            Ok(Composition {
                _device: composition,
                _target: target,
                _visual: visual,
                _surface: surface,
            })
        }
    }
}
