# Chronos

A lightweight, customizable desktop clock for Windows 10 and 11, written in Rust with
[egui](https://github.com/emilk/egui)/eframe.

> **Status:** Phase 2 (clock engine). The window shows the live time (`HH:MM:SS`) with the
> date underneath and repaints once per second. Right-click opens a menu (Settings…, Quit);
> the settings window has only an About page so far. Appearance is fixed until Phase 3.

## Goals

- Show the time (HH:MM:SS) with the date underneath, fully customizable.
- Use as little memory and CPU as practical while idle: no busy loops, no extra threads,
  no network access, no telemetry.
- Keep preferences in a plain TOML file instead of a database.

## Building

Requirements:

- Rust 1.95 or newer (stable, MSVC toolchain), installed via [rustup](https://rustup.rs).
  eframe 0.38 sets that minimum.
- Microsoft C++ Build Tools (Visual Studio 2019 or newer) with the Windows 10/11 SDK.

```powershell
cargo run                 # debug build, console visible for logs
cargo run --release       # optimized build, no console window
cargo test
```

Enable diagnostic logging in debug builds with `$env:RUST_LOG = "debug"`.

The release binary is written to `target\release\chronos.exe`.

## Architecture

Chronos is one binary split into layered modules with one-way dependencies. The controller
coordinates and the other subsystems don't know about each other.

```text
app.rs + state.rs      controller: owns AppState, routes input, schedules repaints
├── clock/             reads and formats the time and date              (Phase 2)
├── renderer/          draws prepared clock data                        (Phase 2–3)
├── settings/          typed preferences, validation, TOML persistence  (Phase 3–4)
├── ui/                settings window
└── platform/windows/  Win32 integration: tray, click-through, startup  (Phase 5)
```

| Module | Responsibility | Introduced |
|---|---|---|
| `lib.rs` | Library crate holding the GUI- and OS-independent core (`clock`, later `settings`) | Phase 2 |
| `main.rs` | Entry point: logging setup, launches eframe | Phase 1 |
| `app.rs` | Application controller: owns `AppState`, routes interaction, window options | Phase 1 |
| `state.rs` | Centralized `AppState` (settings, clock data, UI flags) | Phase 1 |
| `ui/` | Settings window (separate OS window, created only while open) | Phase 1 (About only) |
| `clock/` | `engine.rs` reads the system clock, decides what changed and when to update next. `formatter.rs` formats time and date. `data.rs` holds the display-ready `ClockData` | Phase 2 |
| `renderer/` | `clock_view.rs` draws prepared `ClockData`. It never reads the clock itself | Phase 2 (fixed style), Phase 3 (settings) |
| `settings/` | Typed settings model, defaults, validation, TOML persistence with debounced saves | Phase 3–4 |
| `platform/windows/` | Always-on-top, borderless, click-through, startup, tray: all `unsafe` Win32 code goes here | Phase 5 |
| `utils/paths.rs` | `%APPDATA%\Chronos` resolution | Phase 4 |

Modules are added when their code is written, not ahead of time. The library crate
(`lib.rs`) contains only code with no egui or Windows dependency, so the integration tests
in `tests/` can exercise it directly and it can be reused on another OS.

### How the clock ticks

1. Each frame, the controller reads the system clock **once** (`clock::local_now()`).
2. `ClockEngine::update` compares that time with what `ClockData` currently shows. It
   reformats the time only when the displayed second (or minute) changes, and the date
   only when the calendar day or the format options change. Text is written into reused
   `String` buffers, so steady-state ticks don't allocate.
3. The renderer paints `ClockData`.
4. The controller asks egui for **one** repaint at `ClockEngine::next_update_in(now)`: the
   next whole second (or minute, if seconds are hidden) plus 20 ms of slack, so the
   repaint lands just after the boundary.

Nothing counts ticks. Every frame re-reads the wall clock and the delay is recomputed each
time, so time-zone changes, manual clock adjustments and resume from sleep are corrected at
the next tick. While the window is minimized no frames run, so the clock stops ticking
until it is restored.

### Key decisions

- **egui is used via `eframe::egui`** rather than as a separate dependency, so the two
  versions can never drift apart.
- **The glow (OpenGL) renderer instead of wgpu**, which is eframe 0.38's default. It has
  a smaller idle memory footprint and starts faster. Default eframe features (accesskit,
  clipboard, links, system fonts, Wayland/X11, the web screen reader) are disabled. eframe
  0.38's `system_fonts` feature will be evaluated in Phase 3 for loading Windows fonts.
- **Reactive repainting.** egui only redraws on input. The clock requests one repaint at
  the next second (or minute) boundary, computed from the system clock, so there is no
  polling loop and no timer thread.
- **The settings window is an egui viewport** that exists only while open. When it's
  closed it costs no window, no GL context and no per-frame UI work.
- **Dependencies are added in the phase that uses them** (chrono in 2; serde, toml and
  directories in 4; windows in 5) instead of all up front. chrono uses only its `clock`
  feature.
- **Time formatting is hand-written instead of using chrono's strftime.** There's no
  per-tick pattern parsing and no runtime format errors, and 12-hour edge cases (12 AM and
  12 PM) are explicit. Weekday and month names are English only.
- **The engine takes the time as a parameter** rather than reading the clock itself, which
  makes midnight, leap-year and clock-jump behaviour deterministic to test.
- **The time uses a monospace font** for now, so digits don't shift sideways each second.
  Phase 3 makes fonts configurable.

### Known risks and framework limitations

| Risk | Impact | Mitigation |
|---|---|---|
| eframe/OpenGL idle memory | The < 30 MB RAM target may be tight: a GL context plus font atlas typically uses about 20–40 MB of working set | Measure in every phase and report the real numbers. Trim fonts and features |
| Per-element transparency | `SetLayeredWindowAttributes(LWA_ALPHA)` fades the *whole* window, text included | Use eframe's transparent framebuffer (per-pixel alpha via DWM) first. Fall back to layered-window alpha only if a driver breaks it |
| Click-through recovery | A click-through window gets no mouse input, so the user could lose control of it | Keep a system tray menu (and/or a global hotkey) that is always reachable. Never persist click-through without a way out |
| Tray and hotkeys under winit | winit owns the message loop and doesn't expose its window procedure | Create a hidden message-only window with its own window procedure for tray/hotkey messages. It is dispatched on the same thread, so no extra thread is needed |
| System fonts | egui doesn't use Windows font rendering. Fonts must be loaded from TTF/OTF files, and weights only exist where a matching file exists (no synthetic bold) | Resolve family → file, load only the selected font, fall back to the built-in font |
| Sleep/resume and clock changes | A scheduled repaint could fire late after resume | Every repaint reads the system clock directly. Phase 6 tests resume behavior explicitly |

## Measurements

Release build, measured with `tasklist` on Windows 11 with Intel integrated graphics
(OpenGL driver `igxelpicd64.dll`).

| Phase | Binary size | Working set (idle) | CPU time while idle | Notes |
|---|---|---|---|---|
| 1 | 3.6 MB | ~87 MB, flat | 0 s over 30 s | No clock or ticks yet. The Intel OpenGL driver DLL alone is ~21 MB |
| 2 | 3.7 MB | ~83 MB, flat | < 1 s over 60 s | Trace log confirms one frame per second, about 21 ms after each boundary, when not interacting |

The tick itself adds no measurable memory: the working set stays flat while ticking.

Working set includes shared system and driver DLL pages, so it overstates what Chronos
itself costs. Private bytes are the fairer number to compare against the 30 MB target.
Either way, the OpenGL driver is the main cost, and Phase 6 will compare it against wgpu
(DirectX 12) on the same machine.

## Known issues

- **`taskkill` without `/F` can leave Chronos running but frozen.** In one test the window
  stopped repainting and the process didn't exit. The likely cause is that `taskkill`
  sends `WM_CLOSE` to every top-level window, including winit's hidden internal window, which
  breaks winit's timers and wake-ups. Closing with the X button or right-click → Quit exits
  cleanly. To be investigated in Phase 5/6, since installers and Task Manager's "End task"
  close apps the same way.
- Release builds have no console, so log output is discarded. Phase 6 may add a log file.

## Development phases

1. **Foundation**: Cargo project, eframe window, app state ✅
2. **Clock engine**: time/date retrieval, formatting, tick scheduling ✅
3. Customization: typography, colours, transparency, live preview
4. Persistence: TOML config in `%APPDATA%\Chronos\config.toml`
5. Native Windows integration: always-on-top, borderless, click-through, startup, tray
6. Optimization: CPU and memory profiling, sleep/resume, long-running stability
7. Packaging: icon, standalone executable, install documentation

## Privacy

Chronos makes no network connections and collects no data.

## License

Not yet chosen.
