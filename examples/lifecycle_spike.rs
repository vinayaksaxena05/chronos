//! Phase 5B spike: can Chronos run its own Win32 message loop (the desktop
//! clock) and open the egui settings window on demand, repeatedly?
//!
//! Runs unattended for about 25 s:
//!   own loop 5 s → eframe window 4 s → own loop 5 s → eframe window 4 s → own loop 5 s
//! A 250 ms `SetTimer` on our own hidden window counts ticks in every stage.
//! Ticks must keep arriving while eframe runs (winit's loop dispatches every
//! window on the thread) and after each eframe run returns.
//!
//! ```powershell
//! cargo run --release --example lifecycle_spike
//! ```

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    spike::main();
}

#[cfg(windows)]
mod spike {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use eframe::egui;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        RegisterClassExW, SetTimer, TranslateMessage, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW,
        WS_POPUP,
    };
    use windows::core::w;

    static TICKS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_TIMER {
            TICKS.fetch_add(1, Ordering::SeqCst);
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn own_loop(label: &str, duration: Duration) {
        let start = TICKS.load(Ordering::SeqCst);
        let deadline = Instant::now() + duration;
        let mut msg = MSG::default();
        while Instant::now() < deadline {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        report(label, start, duration);
    }

    fn report(label: &str, start: u32, duration: Duration) {
        let ticks = TICKS.load(Ordering::SeqCst) - start;
        let expected = duration.as_millis() / 250;
        println!("{label:<28} {ticks:>3} ticks (expected ~{expected})");
    }

    struct SelfClosing {
        opened: Instant,
        after: Duration,
    }

    impl eframe::App for SelfClosing {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Settings (spike)");
                ui.label(format!(
                    "own-window ticks so far: {}",
                    TICKS.load(Ordering::SeqCst)
                ));
            });
            if self.opened.elapsed() >= self.after {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }

    fn run_eframe(label: &str, duration: Duration) {
        let start = TICKS.load(Ordering::SeqCst);
        let opened = Instant::now();
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([320.0, 120.0]),
            renderer: eframe::Renderer::Glow,
            run_and_return: true,
            ..Default::default()
        };
        let result = eframe::run_native(
            "Chronos spike",
            options,
            Box::new(move |_cc| {
                Ok(Box::new(SelfClosing {
                    opened,
                    after: duration,
                }))
            }),
        );
        println!(
            "{label:<28} run_native returned {:?} after {:?}",
            result.is_ok(),
            opened.elapsed()
        );
        report(label, start, opened.elapsed());
    }

    pub fn main() {
        unsafe {
            let instance = GetModuleHandleW(None).expect("module");
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("ChronosSpike"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("ChronosSpike"),
                w!("spike"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .expect("window");
            SetTimer(Some(hwnd), 1, 250, None);
        }
        println!("pid {}", std::process::id());

        own_loop("1. own loop", Duration::from_secs(5));
        run_eframe("2. eframe run #1", Duration::from_secs(4));
        own_loop("3. own loop after #1", Duration::from_secs(5));
        run_eframe("4. eframe run #2", Duration::from_secs(4));
        own_loop("5. own loop after #2", Duration::from_secs(5));
        println!("done");
    }
}
