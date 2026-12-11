# Chronos

A lightweight, customizable desktop clock for Windows 10 and 11, written in Rust with
[egui](https://github.com/emilk/egui)/eframe.

> **Status:** Phase 4 (persistence). The time and date are fully customizable from a
> settings window (right-click → Settings…): 12/24-hour, seconds, date format and weekday;
> any installed font, size and weight; colours; separate opacity for the background, time
> and date; alignment, text scale and window size. Every change shows live on the clock
> and is saved to `%APPDATA%\Chronos\config.toml` about a second later.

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

## Configuration

Settings are saved to `%APPDATA%\Chronos\config.toml` (usually
`C:\Users\<you>\AppData\Roaming\Chronos\config.toml`). Settings → About shows the exact
path and has an **Open folder** button. The file is created with the defaults on first run:

```toml
config_version = 1

[clock]
use_24_hour = true
show_seconds = true
show_date = true
show_weekday = true
date_format = "d month yyyy"   # or "dd/mm/yyyy", "dd-mm-yyyy", "yyyy-mm-dd"

[typography]
time_font = "Arial"            # any installed font family
date_font = "Arial"
time_size = 64.0               # points, 8–300
date_size = 18.0               # points, 6–150
time_weight = 400              # 100–900
date_weight = 400

[appearance]
time_color = "#FFFFFF"
date_color = "#AAAAAA"
background_color = "#10151F"
window_opacity = 0.9           # 0.0–1.0, background only
time_opacity = 1.0
date_opacity = 0.75

[layout]
horizontal_align = "center"    # left, center, right
vertical_align = "center"      # top, center, bottom
scale = 1.0                    # 0.25–4.0
window_width = 320.0
window_height = 110.0
```

You can edit it while Chronos is closed. Problems are handled without losing the rest of
the file:

| Problem in the file | What happens |
|---|---|
| A value is missing | That value uses its default |
| A value has the wrong type or an unknown name, e.g. `time_size = "big"` | That value alone falls back to its default |
| A number is out of range, e.g. `window_opacity = 7` | It's clamped into range (`1.0`) |
| An unknown setting or section | Ignored |
| The file isn't valid TOML at all | It's renamed to `config.toml.broken` and the defaults are used |
| `config_version` is newer than this Chronos | Known values are read and the rest ignored |

Every problem is listed under Settings → About, so it's visible without a console.

To try settings without touching your real ones, point Chronos at another file:
`$env:CHRONOS_CONFIG = "D:\test\config.toml"`.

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
| `lib.rs` | Library crate holding the GUI- and OS-independent core (`clock`, `settings`, `utils`) | Phase 2 |
| `main.rs` | Entry point: logging setup, launches eframe | Phase 1 |
| `app.rs` | Application controller: owns `AppState`, routes interaction, window options | Phase 1 |
| `state.rs` | Centralized `AppState` (settings, clock data, UI flags) | Phase 1 |
| `clock/` | `engine.rs` reads the system clock, decides what changed and when to update next. `formatter.rs` formats time and date. `data.rs` holds the display-ready `ClockData` | Phase 2 |
| `renderer/` | `clock_view.rs` draws `ClockData`, aligned and shrunk to fit. `font_manager.rs` loads the chosen system fonts. `appearance.rs` turns colours and opacity into egui colours. Nothing here reads the clock | Phase 2–3 |
| `settings/` | `model.rs` holds the typed `Settings` (enums for fixed choices, `Rgb` colours). `defaults.rs` and `validation.rs` hold the defaults and range limits, with repairs. `manager.rs` loads and saves `config.toml`, and its `ConfigStore` debounces saves | Phase 3–4 |
| `ui/` | Settings window, a separate OS window created only while open. `settings_window.rs` has the tabs, General and About. `appearance_panel.rs` has Typography, Appearance and Layout | Phase 1–3 |
| `platform/` | OS integration. `open_folder` (Phase 4) opens the config folder in Explorer. Phase 5 adds always-on-top, borderless, click-through, startup and tray under `windows/`, where all `unsafe` Win32 code goes | Phase 4–5 |
| `utils/paths.rs` | Config file location: `%APPDATA%\Chronos\config.toml`, or `CHRONOS_CONFIG` | Phase 4 |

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
- **The default font is Arial.** Its digits are all the same width, so the time doesn't
  shift sideways as it ticks.

### Fonts

- **System fonts are found with `fontique`** (from the linebender project), which asks
  DirectWrite for one family by name and picks the face nearest the requested weight. It
  never loads every installed font, and Chronos needs no `unsafe` code of its own for this.
- **Only the two selected faces are loaded.** Font files are memory-mapped, not copied,
  and handed to egui as named families (`chronos-time`, `chronos-date`), with egui's
  built-in fonts behind them for any missing characters.
- **Weights:** a variable font (e.g. Segoe UI Variable) is drawn at the exact weight,
  clamped to its range. Any other font uses the nearest installed face, since egui can't
  synthesize bold. The settings window shows which weight is actually drawn.
- **Missing fonts:** a font that isn't installed or can't be read falls back to the
  built-in font. The settings window shows a warning, and the clock keeps working.
- **The family list for the picker** is built only while the settings window is open, and
  freed when it closes. Names are shown in the UI font, since previewing each family would
  load every font.

### Transparency and layout

- **Per-pixel alpha.** The window is created transparent and clears to fully transparent.
  The background is then painted with its own colour and opacity, and the time and date
  each with theirs, so a 0% background leaves the text fully visible.
- **No clipping.** If the text at its configured size doesn't fit the window, the whole
  block shrinks uniformly. It grows back only when there's 5% spare room, so proportional
  fonts don't flicker. Font sizes are rounded to whole points, so live resizing reuses a
  few glyph sizes instead of filling the font atlas.
- **Window size is two-way.** Dragging the window edges updates the setting, and editing
  the setting resizes the window.
- **The settings window opens beside the clock,** so the clock serves as the live
  preview. There's no separate preview widget, which saves rendering everything twice.

### Persistence

- **TOML via serde, one table per settings group.** Fixed choices are written as readable
  words (`"center"`, `"dd/mm/yyyy"`) and colours as `#RRGGBB`. Numbers are written in
  their shortest form (`0.9`, not the `0.8999999761581421` that widening an `f32` gives).
- **Loading never fails, and checks each value on its own.** The file is merged
  key by key into the defaults, with each value checked against otherwise-default
  settings, so one bad value can't discard the rest of the file. The result then goes
  through the same validation as the settings window.
- **Saves are debounced and atomic.** Every edit restarts a one-second timer, so dragging a
  slider for ten seconds produces one write. The controller wakes for the save only if it
  comes before the next clock tick. The file is written to `config.toml.tmp` and renamed
  over the old one, so a crash mid-save can't corrupt it. Any unsaved change is written
  on exit.
- **Failed saves aren't retried in a loop.** The error is logged and shown under
  Settings → About, and the next edit tries again.
- **Resizing the window counts as an edit,** apart from sub-point DPI rounding, so
  opening the app never triggers a save by itself.
- **Versioned.** `config_version = 1` is written at the top. A future layout change adds a
  migration in `manager.rs`. A file from a newer Chronos is still read for the values this
  version knows.
- **No database, and no writes on a normal start.** The only startup write is creating
  the file the first time.

### Known risks and framework limitations

| Risk | Impact | Mitigation |
|---|---|---|
| eframe/OpenGL idle memory | The < 30 MB RAM target may be tight: a GL context plus font atlas typically uses about 20–40 MB of working set | Measure in every phase and report the real numbers. Trim fonts and features |
| Per-element transparency | `SetLayeredWindowAttributes(LWA_ALPHA)` fades the *whole* window, text included | Use eframe's transparent framebuffer (per-pixel alpha via DWM) first. Fall back to layered-window alpha only if a driver breaks it |
| Click-through recovery | A click-through window gets no mouse input, so the user could lose control of it | Keep a system tray menu (and/or a global hotkey) that is always reachable. Never persist click-through without a way out |
| Tray and hotkeys under winit | winit owns the message loop and doesn't expose its window procedure | Create a hidden message-only window with its own window procedure for tray/hotkey messages. It is dispatched on the same thread, so no extra thread is needed |
| System fonts | egui doesn't use Windows font rendering. Fonts must be loaded from TTF/OTF files, and weights only exist where a matching file exists (no synthetic bold) | Resolved in Phase 3: fontique finds the family through DirectWrite, only the selected faces are loaded, variable fonts get exact weights, and missing fonts fall back to the built-in font |
| Sleep/resume and clock changes | A scheduled repaint could fire late after resume | Every repaint reads the system clock directly. Phase 6 tests resume behavior explicitly |

## Measurements

Release build, measured with `tasklist` on Windows 11 with Intel integrated graphics
(OpenGL driver `igxelpicd64.dll`).

| Phase | Binary size | Working set (idle) | CPU time while idle | Notes |
|---|---|---|---|---|
| 1 | 3.6 MB | ~87 MB, flat | 0 s over 30 s | No clock or ticks yet. The Intel OpenGL driver DLL alone is ~21 MB |
| 2 | 3.7 MB | ~83 MB, flat | < 1 s over 60 s | Trace log confirms one frame per second, about 21 ms after each boundary, when not interacting |
| 3 | 3.8 MB | ~92 MB, flat | < 1 s over 60 s | +9 MB over Phase 2: DirectWrite (`dwrite.dll`) and the memory-mapped Arial face, at a larger default size (64 pt) |
| 3, settings open | — | ~131 MB | — | Second OS window with its own GL surface, plus the font-family list |
| 3, after closing settings | — | ~106 MB, flat | — | Not all freed: the allocator keeps some freed memory, and the font atlas keeps glyphs from the sizes and fonts tried |
| 4 | 4.1 MB | ~92 MB, flat | 0 s over 60 s | Same as Phase 3 with default settings: loading the config adds nothing measurable. About 101 MB in the first seconds of startup, before Windows trims the working set |
| 4, 400-wide window, no seconds | — | ~101 MB, flat | 0 s over 30 s | Not yet explained; to be profiled in Phase 6 |

The tick itself adds no measurable memory: the working set stays flat while ticking.

Working set includes shared system and driver DLL pages, so it overstates what Chronos
itself costs. Private bytes are the fairer number to compare against the 30 MB target, and
Phase 6 will measure them. Either way, the OpenGL driver is the main cost, and Phase 6 will
compare it against wgpu (DirectX 12) on the same machine.

## Known issues

- **`taskkill` without `/F` can leave Chronos running but frozen.** In one test the window
  stopped repainting and the process didn't exit. The likely cause is that `taskkill`
  sends `WM_CLOSE` to every top-level window, including winit's hidden internal window, which
  breaks winit's timers and wake-ups. Closing with the X button or right-click → Quit exits
  cleanly. To be investigated in Phase 5/6, since installers and Task Manager's "End task"
  close apps the same way.
- Release builds have no console, so log output is discarded. Phase 6 may add a log file.
- Font weights for non-variable fonts snap to the nearest installed face (e.g. Arial has
  only Regular and Bold). egui can't synthesize bold or italic.
- Loading custom font files (not installed in Windows) isn't supported yet. It needs a
  file-open dialog, which is planned alongside the Phase 5 Windows integration.
- With the normal title bar still present, a transparent background shows the DWM border
  and shadow around it. Borderless mode comes in Phase 5.
- Weekday and month names are English only.
- **One windowless start was seen in Phase 4 testing.** The process was running but its
  window never appeared. It couldn't be reproduced in six further starts, including three
  first runs with no config file. It's being watched in Phase 6.
- A config file with repaired or unknown values is left as it is until the next change is
  saved. That save rewrites it in the current format, which drops unknown keys (including
  ones from a newer Chronos).
- The window position isn't saved yet. It comes with window positioning in Phase 5.

## Development phases

1. **Foundation**: Cargo project, eframe window, app state ✅
2. **Clock engine**: time/date retrieval, formatting, tick scheduling ✅
3. **Customization**: typography, colours, transparency, live preview ✅
4. **Persistence**: TOML config in `%APPDATA%\Chronos\config.toml` ✅
5. Native Windows integration: always-on-top, borderless, click-through, startup, tray
6. Optimization: CPU and memory profiling, sleep/resume, long-running stability
7. Packaging: icon, standalone executable, install documentation

## Privacy

Chronos makes no network connections and collects no data.

## License

Not yet chosen.
