//! Phase 5A research probe: inspects the Windows desktop window hierarchy and
//! tests whether a per-pixel-alpha layered child window can live on the
//! desktop layer (behind icons, behind applications).
//!
//! ```powershell
//! cargo run --example desktop_probe            # read-only: print the hierarchy
//! cargo run --example desktop_probe -- attach 30   # experiment for 30 s, then clean up
//! ```
//!
//! `attach` sends Progman the undocumented 0x052C message that wallpaper
//! engines use to make Explorer create its wallpaper `WorkerW` (harmless; it
//! lasts until Explorer restarts), then shows a test pattern for the given
//! number of seconds and destroys it. Nothing else is changed.
//!
//! Not part of Chronos itself; kept so the investigation can be repeated on
//! other Windows builds (notably Windows 10).

#[cfg(not(windows))]
fn main() {
    eprintln!("desktop_probe only runs on Windows");
}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe {
    use std::mem::size_of;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        HGDIOBJ, ReleaseDC, SelectObject,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
        EnumWindows, FindWindowExW, FindWindowW, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetParent,
        GetShellWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
        IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN,
        SMTO_NORMAL, SWP_NOACTIVATE, SendMessageTimeoutW, SetWindowPos, TranslateMessage,
        ULW_ALPHA, UpdateLayeredWindow, WNDCLASSEXW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_VISIBLE,
    };
    use windows::core::{BOOL, PCWSTR, w};

    const SPAWN_WORKERW: u32 = 0x052C;
    const PATTERN_W: i32 = 360;
    const PATTERN_H: i32 = 140;

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        match args.get(1).map(String::as_str) {
            None | Some("dump") => dump("current desktop hierarchy"),
            Some("attach") => {
                let seconds = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(20);
                let at = args
                    .get(3)
                    .zip(args.get(4))
                    .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                let into_workerw = args.get(5).is_some_and(|p| p == "workerw");
                let kind = match args.get(6).map(String::as_str) {
                    Some("opaque") => Kind::Opaque,
                    Some("dcomp") => Kind::DirectComposition,
                    _ => Kind::Layered,
                };
                attach(seconds, at, into_workerw, kind);
            }
            Some(other) => eprintln!(
                "unknown mode {other:?}; use `dump` or \
                 `attach [seconds] [x y] [progman|workerw] [layered|opaque]`"
            ),
        }
    }

    // --- Reading the hierarchy ------------------------------------------------

    fn class_of(hwnd: HWND) -> String {
        let mut buffer = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }

    fn title_of(hwnd: HWND) -> String {
        let mut buffer = [0u16; 128];
        let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }

    fn describe(hwnd: HWND) -> String {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetWindowRect(hwnd, &mut rect);
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let parent = GetParent(hwnd).unwrap_or_default();
            format!(
                "{:?} class={:?} title={:?} visible={} rect=({},{})-({},{}) style={style:#010x} ex={ex_style:#010x} parent={:?}",
                hwnd.0,
                class_of(hwnd),
                title_of(hwnd),
                IsWindowVisible(hwnd).as_bool(),
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                parent.0,
            )
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let windows = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
        windows.push(hwnd);
        true.into()
    }

    fn top_level_windows() -> Vec<HWND> {
        let mut windows: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize));
        }
        windows
    }

    fn children_of(parent: HWND) -> Vec<HWND> {
        let mut windows: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumChildWindows(
                Some(parent),
                Some(collect),
                LPARAM(&mut windows as *mut _ as isize),
            );
        }
        windows
    }

    fn dump(heading: &str) {
        println!("== {heading} ==");
        let shell = unsafe { GetShellWindow() };
        println!("GetShellWindow: {:?} ({})", shell.0, class_of(shell));

        // Top-level windows in Z-order (first = topmost). Only the desktop
        // shell's windows are printed, with their position in the order.
        let all = top_level_windows();
        for (z, hwnd) in all.iter().enumerate() {
            let class = class_of(*hwnd);
            let has_defview = children_of(*hwnd)
                .iter()
                .any(|child| class_of(*child) == "SHELLDLL_DefView");
            if class == "Progman" || class == "WorkerW" || class == "Shell_TrayWnd" || has_defview {
                println!("[z {z:>3}/{}] {}", all.len(), describe(*hwnd));
                for child in children_of(*hwnd) {
                    let child_class = class_of(child);
                    if matches!(
                        child_class.as_str(),
                        "SHELLDLL_DefView"
                            | "SysListView32"
                            | "WorkerW"
                            | "ChronosProbe"
                            | "ChronosDesktopClock"
                            | "ChronosMediaIndicator"
                    ) {
                        println!("        child {}", describe(child));
                    }
                }
            }
        }
        println!();
    }

    // --- Experiment --------------------------------------------------------------

    /// Where a desktop-layer window would go, by the hierarchy found.
    enum Host {
        /// Windows 10 / 11 before 24H2: SHELLDLL_DefView lives in a top-level
        /// WorkerW; the wallpaper WorkerW is the next top-level window behind
        /// it. Children of that WorkerW are drawn over the wallpaper, under
        /// the icons.
        Classic { workerw: HWND },
        /// Windows 11 24H2 and later: SHELLDLL_DefView and the wallpaper
        /// WorkerW are both children of Progman. A child of Progman placed
        /// just below SHELLDLL_DefView sits between icons and wallpaper.
        ProgmanChildren { progman: HWND, defview: HWND },
    }

    fn find_host() -> Option<Host> {
        unsafe {
            let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
            let mut result = 0usize;
            let sent = SendMessageTimeoutW(
                progman,
                SPAWN_WORKERW,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );
            println!(
                "sent 0x052C to Progman {:?}: returned {}",
                progman.0, sent.0
            );

            // Which window holds the icon view?
            let defview_owner = top_level_windows().into_iter().find(|hwnd| {
                FindWindowExW(Some(*hwnd), None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok()
            })?;
            let defview = FindWindowExW(
                Some(defview_owner),
                None,
                w!("SHELLDLL_DefView"),
                PCWSTR::null(),
            )
            .ok()?;
            println!(
                "SHELLDLL_DefView {:?} is inside {:?} ({})",
                defview.0,
                defview_owner.0,
                class_of(defview_owner)
            );

            if defview_owner == progman {
                Some(Host::ProgmanChildren { progman, defview })
            } else {
                let workerw =
                    FindWindowExW(None, Some(defview_owner), w!("WorkerW"), PCWSTR::null()).ok()?;
                Some(Host::Classic { workerw })
            }
        }
    }

    /// Paints opaque (non-layered) probe windows solid red; layered ones are
    /// drawn by `UpdateLayeredWindow` instead and never get WM_PAINT content.
    unsafe extern "system" fn probe_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        use windows::Win32::Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, EndPaint, FillRect, PAINTSTRUCT,
        };
        use windows::Win32::UI::WindowsAndMessaging::WM_PAINT;
        if msg == WM_PAINT {
            unsafe {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let brush = CreateSolidBrush(COLORREF(0x0000_00FF)); // red (BGR)
                FillRect(dc, &paint.rcPaint, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
                let _ = EndPaint(hwnd, &paint);
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Premultiplied BGRA test pattern on a fully transparent background:
    /// an opaque white bar ("time"), a 50% white bar ("date") and an
    /// anti-aliased ring, to check alpha and edge quality.
    fn pattern() -> Vec<u8> {
        let mut pixels = vec![0u8; (PATTERN_W * PATTERN_H * 4) as usize];
        let mut put = |x: i32, y: i32, alpha: f32| {
            let i = ((y * PATTERN_W + x) * 4) as usize;
            let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            pixels[i..i + 4].copy_from_slice(&[a, a, a, a]); // white, premultiplied
        };
        for y in 0..PATTERN_H {
            for x in 0..PATTERN_W {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                if (40..PATTERN_W - 20).contains(&x) && (20..70).contains(&y) {
                    put(x, y, 1.0);
                } else if (40..PATTERN_W - 60).contains(&x) && (90..115).contains(&y) {
                    put(x, y, 0.5);
                } else {
                    let d = ((fx - 18.0).powi(2) + (fy - 45.0).powi(2)).sqrt();
                    let ring = (2.5 - (d - 12.0).abs()).clamp(0.0, 1.0);
                    if ring > 0.0 {
                        put(x, y, ring);
                    }
                }
            }
        }
        pixels
    }

    /// How the probe window's content is produced.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Kind {
        /// WS_EX_LAYERED + UpdateLayeredWindow, per-pixel alpha via GDI.
        Layered,
        /// Plain GDI child painting solid red.
        Opaque,
        /// Plain child whose content is a premultiplied-alpha
        /// DirectComposition surface (how Explorer itself draws on 24H2+).
        DirectComposition,
    }

    /// Keeps the DirectComposition objects alive while the probe runs.
    struct Composition {
        _device: windows::Win32::Graphics::DirectComposition::IDCompositionDevice,
        _target: windows::Win32::Graphics::DirectComposition::IDCompositionTarget,
        _visual: windows::Win32::Graphics::DirectComposition::IDCompositionVisual,
        _surface: windows::Win32::Graphics::DirectComposition::IDCompositionSurface,
    }

    /// Shows `pixels` (premultiplied BGRA) in `hwnd` through DirectComposition.
    fn compose(hwnd: HWND, pixels: &[u8]) -> windows::core::Result<Composition> {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
            ID3D11Device, ID3D11Texture2D,
        };
        use windows::Win32::Graphics::DirectComposition::{
            DCompositionCreateDevice, IDCompositionDevice,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
        };
        use windows::Win32::Graphics::Dxgi::IDXGIDevice;
        use windows::core::Interface;

        unsafe {
            let mut device: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.expect("D3D11 device");
            let context = device.GetImmediateContext()?;
            let dxgi: IDXGIDevice = device.cast()?;

            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            let surface = composition.CreateSurface(
                PATTERN_W as u32,
                PATTERN_H as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;

            let mut offset = POINT::default();
            let texture: ID3D11Texture2D = surface.BeginDraw(None, &mut offset)?;
            let region = D3D11_BOX {
                left: offset.x as u32,
                top: offset.y as u32,
                front: 0,
                right: (offset.x + PATTERN_W) as u32,
                bottom: (offset.y + PATTERN_H) as u32,
                back: 1,
            };
            context.UpdateSubresource(
                &texture,
                0,
                Some(&region),
                pixels.as_ptr().cast(),
                (PATTERN_W * 4) as u32,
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

    /// `at` is the pattern's top-left in screen pixels; default: screen centre.
    /// `into_workerw` (24H2+ layout only) parents the probe to Progman's
    /// WorkerW child instead of to Progman. `kind` selects how the probe's
    /// content is drawn.
    fn attach(seconds: u64, at: Option<(i32, i32)>, into_workerw: bool, kind: Kind) {
        let layered = kind == Kind::Layered;
        dump("before");
        let Some(host) = find_host() else {
            println!("RESULT: no desktop host found");
            return;
        };
        let (parent, insert_after, layout) = match host {
            Host::Classic { workerw } => {
                (workerw, None, "classic (top-level WorkerW behind DefView)")
            }
            Host::ProgmanChildren { progman, .. } if into_workerw => {
                match unsafe { FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null()) } {
                    Ok(workerw) => (workerw, None, "24H2+ (inside Progman's WorkerW child)"),
                    Err(_) => {
                        println!("RESULT: Progman has no WorkerW child");
                        return;
                    }
                }
            }
            Host::ProgmanChildren { progman, defview } => (
                progman,
                Some(defview),
                "24H2+ (Progman child, below SHELLDLL_DefView)",
            ),
        };
        println!(
            "layout: {layout}; parent {:?} ({}); window: {kind:?}",
            parent.0,
            class_of(parent),
        );

        unsafe {
            let instance = GetModuleHandleW(None).expect("module handle");
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(probe_proc),
                hInstance: instance.into(),
                lpszClassName: w!("ChronosProbe"),
                ..Default::default()
            };
            RegisterClassExW(&class);

            // Screen position converted to the parent's client coordinates
            // (the host spans the virtual screen).
            let mut parent_rect = RECT::default();
            let _ = GetWindowRect(parent, &mut parent_rect);
            let (screen_x, screen_y) = at.unwrap_or((
                GetSystemMetrics(SM_CXSCREEN) / 2 - PATTERN_W / 2,
                GetSystemMetrics(SM_CYSCREEN) / 2 - PATTERN_H / 2,
            ));
            let x = screen_x - parent_rect.left;
            let y = screen_y - parent_rect.top;

            let ex_style = if layered {
                WS_EX_LAYERED | WS_EX_NOACTIVATE
            } else {
                WS_EX_NOACTIVATE
            };
            let hwnd = match CreateWindowExW(
                ex_style,
                w!("ChronosProbe"),
                w!("Chronos desktop probe"),
                WS_CHILD | WS_VISIBLE,
                x,
                y,
                PATTERN_W,
                PATTERN_H,
                Some(parent),
                None,
                Some(instance.into()),
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    println!("RESULT: creating a layered child window failed: {error}");
                    return;
                }
            };

            // Per-pixel alpha content via a 32-bit premultiplied DIB.
            let pixels = pattern();
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: PATTERN_W,
                    biHeight: -PATTERN_H, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("DIB section");
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
            let old = SelectObject(memory, HGDIOBJ(bitmap.0));

            let size = SIZE {
                cx: PATTERN_W,
                cy: PATTERN_H,
            };
            let source = POINT::default();
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _composition = if kind == Kind::DirectComposition {
                match compose(hwnd, &pixels) {
                    Ok(composition) => {
                        println!("DirectComposition: surface committed");
                        Some(composition)
                    }
                    Err(error) => {
                        println!("DirectComposition failed: {error}");
                        None
                    }
                }
            } else {
                None
            };
            if layered {
                let updated = UpdateLayeredWindow(
                    hwnd,
                    Some(screen),
                    None,
                    Some(&size),
                    Some(memory),
                    Some(&source),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                println!("UpdateLayeredWindow: {updated:?}");
            }

            if let Some(defview) = insert_after {
                // Directly below the icon view in Progman's child Z-order.
                let placed = SetWindowPos(
                    hwnd,
                    Some(defview),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
                );
                println!("placed below SHELLDLL_DefView: {placed:?}");
            }

            dump("while attached");
            let deadline = Instant::now() + Duration::from_secs(seconds);
            let mut msg = MSG::default();
            let pump = |until: Instant, msg: &mut MSG| {
                while Instant::now() < until {
                    while PeekMessageW(msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(msg);
                        DispatchMessageW(msg);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            };

            // Let it paint and DWM compose, then read what is actually on
            // screen. GDI reads of the screen DC return DWM's composed output,
            // so this doesn't depend on any screenshot tool.
            pump(Instant::now() + Duration::from_millis(1500), &mut msg);
            for (label, dx, dy) in [
                ("opaque bar / red area", 200, 45),
                ("50% bar / red area", 150, 100),
                ("transparent corner / red area", 5, 130),
                ("outside the probe", -40, 45),
            ] {
                let colour =
                    windows::Win32::Graphics::Gdi::GetPixel(screen, screen_x + dx, screen_y + dy);
                let (r, g, b) = (
                    colour.0 & 0xFF,
                    (colour.0 >> 8) & 0xFF,
                    (colour.0 >> 16) & 0xFF,
                );
                println!(
                    "SAMPLE {label:>30} at ({}, {}): rgb({r}, {g}, {b})",
                    screen_x + dx,
                    screen_y + dy
                );
            }
            println!(
                "RESULT: probe window attached for {seconds} s at screen ({screen_x}, {screen_y})"
            );
            pump(deadline, &mut msg);

            SelectObject(memory, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            let _ = DestroyWindow(hwnd);
            println!("removed test pattern");
        }
    }
}
