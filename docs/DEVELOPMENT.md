# Chronos: developer guide

Building, configuration, architecture, measurements and project history. For what Chronos
is and how to use it, see the [README](../README.md).

> **Status:** v0.1.0, all seven phases done. Chronos is a single standalone `chronos.exe`
> (see [Installing](#installing)). The desktop clock idles at about 10 MB private memory
> and under 0.1% of one CPU core. Revision 2 (desktop-layer integration) is complete
> on Windows 11; its validation matrix is in [desktop-integration.md](desktop-integration.md#15-phase-5f-validation-matrix). By default the clock is
> part of the Windows desktop: only the time and date are drawn, over the wallpaper and
> under the desktop icons, with a fully transparent background. Every application covers
> it, and it never takes a click. Settings open from the tray icon. Window mode, the
> Phase 5 floating window, remains available and is used, visibly, if the desktop can't
> host the clock. It docks to any of nine positions on any monitor, or wherever you drag
> it, and comes back by itself when Explorer restarts. Settings are saved to `%APPDATA%\Chronos\config.toml`.

## Goals

- Show the time (HH:MM:SS) with the date underneath, fully customizable.
- Use as little memory and CPU as practical while idle: no busy loops, no extra threads,
  no network access, no telemetry.
- Keep preferences in a plain TOML file instead of a database.

## Installing

Chronos is a single program file with nothing to install.

1. Download `chronos.exe` from the
   [Releases page](https://github.com/vinayaksaxena05/chronos/releases).
2. Put it somewhere permanent, for example `%LOCALAPPDATA%\Programs\Chronos\`.
   **Start with Windows** remembers this location, so move the file before turning that on.
3. Double-click it. The clock appears on the desktop, and its tray icon opens Settings.

The file isn't code-signed, so the first time Windows SmartScreen may say it "protected your
PC". Choose **More info → Run anyway** if you trust the download.

Chronos needs no administrator rights, and no Visual C++ runtime: the C runtime is built
in.

**Supported Windows versions:** Windows 11 (tested on build 26300) and Windows 10 version
1703 or later (supported by design, not yet tested), 64-bit (x64) only. The desktop clock
needs Explorer as the shell. Elsewhere Chronos falls back to a floating window and says
why (see
[unsupported shell configurations](desktop-integration.md#unsupported-shell-configurations)).

**Uninstalling:** turn off **Start with Windows** (Settings → Behaviour), quit Chronos
from its tray icon, then delete `chronos.exe` and the `%APPDATA%\Chronos` folder.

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
It's self-contained:

- `build.rs` embeds the icon, version details and application manifest from `assets\`,
  using the Windows SDK's resource compiler `rc.exe`.
- `.cargo\config.toml` links the C runtime statically.
- `assets\chronos.ico` is generated from the icon drawing in `src\utils\icon.rs`;
  regenerate it with `cargo run --example make_icon` after changing that drawing.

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
media_opacity = 0.9            # media panel background

[layout]
horizontal_align = "center"    # left, center, right
vertical_align = "center"      # top, center, bottom
scale = 1.0                    # 0.25–4.0
window_width = 320.0
window_height = 110.0
window_x = 40.0                # added once the window has been placed
window_y = 40.0

[behaviour]
always_on_top = true
borderless = true
click_through = false          # only turns on while the tray icon exists
remember_position = true
fixed_size = false
click_through_hotkey = "Ctrl+Alt+C"   # needs Ctrl, Alt or Win; "" for none

[desktop]
desktop_mode = true
dock_position = "top-right"    # top-left, top-center, … bottom-right, center, custom
monitor = "\\\\.\\DISPLAY2"      # omitted = the primary monitor
margin_x = 32.0                # 0–400, logical pixels from the work area's edges
margin_y = 32.0
custom_x = 0.0                 # for "custom": offset from the monitor's work area
custom_y = 0.0
snap_to_edges = true
show_media = true              # false: no media indicator, no access to media sessions
media_panel = "hover"          # hover or always: when the media panel shows
```

Starting with Windows isn't stored here. It lives in the registry (see below).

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

## Using Chronos

Chronos has two modes, switched in **Settings → Desktop**.

**Desktop mode** (default): the clock is part of the desktop.

| To… | Do this |
|---|---|
| Open settings | Click the Chronos tray icon (it may be under the taskbar's **^**) |
| Quit | Tray icon → right-click → Quit Chronos |
| Switch to window mode | Settings → Desktop → untick **Show the clock on the desktop** |
| Dock it somewhere else | Settings → Desktop → pick a monitor and a position, and set the margins |
| Drag it anywhere | Tray icon → right-click → **Move clock…** (or Settings → Desktop → **Move clock…**), drag the tinted handle, then double-click it, press Esc, or choose **Finish moving** in the tray menu. Left alone, it closes after 2 minutes |

The clock itself never takes a click: desktop icons and the desktop get every click.
Moving it goes through a temporary handle that appears only while you move it. Dropped
near one of the nine positions (with snapping on), it docks there; elsewhere it keeps
that spot, relative to its monitor. It follows the taskbar, resolution and scaling
changes, and returns to its monitor when that is plugged back in (the primary is used
meanwhile). If Explorer restarts (or crashes), the clock and the tray icon come back as soon
as the new desktop is ready; meanwhile Settings → Desktop says it's reconnecting.

**Window mode** (the Phase 5 floating window):

| To… | Do this |
|---|---|
| Move the clock | Drag it anywhere |
| Resize it | Drag an edge or corner (unless **Fixed size** is on) |
| Open settings | Right-click the clock → Settings…, or click the tray icon |
| Turn click-through on or off | Settings → Behaviour, the tray icon's menu, or `Ctrl+Alt+C` |
| Quit | Right-click the clock → Quit, or the tray menu → Quit Chronos |
| Switch to desktop mode | Settings → Desktop → tick **Show the clock on the desktop** |

While click-through is on, the clock ignores the mouse entirely, so the tray icon and the
hotkey are the way back. Click-through is only switched on while the tray icon exists.

In both modes, **Start with Windows** is under Settings → Behaviour → Startup.

Starting with Windows adds a `Chronos` value under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (current user only, no admin rights).
Switching it off in Task Manager's Startup apps is respected, and shown in Settings.

## Architecture

Chronos is one binary split into layered modules with one-way dependencies. The controller
coordinates and the other subsystems don't know about each other.

```text
main.rs                runs desktop mode or window mode until quit or switch
├── desktop.rs         desktop mode: Win32 message loop + desktop clock;   (5B)
│                      opens the egui settings app on demand
├── app.rs + state.rs  window mode: the eframe clock window (Phase 1–5)
├── clock/             reads and formats the time and date              (Phase 2)
├── renderer/          window mode's egui drawing; font list for Settings (Phase 2–3)
├── settings/          typed preferences, validation, TOML persistence  (Phase 3–4)
├── behaviour.rs       window mode behaviour via winit                  (Phase 5)
├── ui/                settings window (shared by both modes)
└── platform/windows/  Win32: desktop host + DirectComposition clock,   (Phase 5–5B)
                       tray, hotkey, startup
```

How the two modes run (see [desktop-integration.md](desktop-integration.md)):

- **Desktop mode** has no egui and no OpenGL while the clock is just showing the time. A
  blocking Win32 message loop wakes only for the clock's one-shot tick timer, the
  debounced save timer, or the tray. Opening Settings runs a small eframe app on the same
  thread with `run_and_return`, so the clock keeps ticking while it's open. Closing it
  frees its OpenGL context, and it can be reopened any number of times.
- **Window mode** is the Phase 5 eframe app, unchanged apart from the Desktop tab.
- **Switching modes** saves the settings and starts the other mode from them, in the same
  process.

| Module | Responsibility | Introduced |
|---|---|---|
| `lib.rs` | Library crate holding the GUI- and OS-independent core (`clock`, `settings`, `utils`) | Phase 2 |
| `main.rs` | Entry point: logging, DPI awareness, runs desktop or window mode until quit, switching between them | Phase 1, 5B |
| `desktop.rs` | Desktop-mode controller: the desktop clock's state, timers and drawing, the message loop, tray commands, and the on-demand settings app | 5B |
| `app.rs` | Window-mode controller: owns `AppState`, routes interaction, window options. Also loads the config at startup | Phase 1 |
| `state.rs` | Centralized `AppState` (settings, clock data, UI flags) | Phase 1 |
| `clock/` | `engine.rs` reads the system clock, decides what changed and when to update next. `formatter.rs` formats time and date. `data.rs` holds the display-ready `ClockData` | Phase 2 |
| `renderer/` | `clock_view.rs` draws `ClockData`, aligned and shrunk to fit. `font_manager.rs` loads the chosen system fonts. `appearance.rs` turns colours and opacity into egui colours. Nothing here reads the clock | Phase 2–3 |
| `settings/` | `model.rs` holds the typed `Settings` (enums for fixed choices, `Rgb` colours). `docking.rs` places the desktop clock on a monitor and snaps a dragged one (pure geometry, unit-tested). `defaults.rs` and `validation.rs` hold the defaults and range limits, with repairs. `manager.rs` loads and saves `config.toml`, and its `ConfigStore` debounces saves | Phase 3–5D |
| `behaviour.rs` | Applies the Behaviour settings through egui viewport commands (sending only what changed), keeps size and position in sync with the settings, moves windows back on-screen, and handles dragging and edge resizing for the borderless window | Phase 5 |
| `ui/` | Settings window, a separate OS window created only while open. `settings_window.rs` has the tabs, General and About. `appearance_panel.rs` has Typography, Appearance and Layout. `behaviour_panel.rs` has Behaviour | Phase 1–5 |
| `platform/` | Platform-neutral interface (`ShellCommand`, `StartupState`, `DesktopScene`, `open_folder`). `windows/` holds all the `unsafe` Win32 code: `desktop_host.rs` (finds the desktop layer), `desktop_window.rs` (the desktop clock window and its timers), `transparency.rs` (DirectComposition surface, Direct2D/DirectWrite text), `tray.rs` (tray icon, menu, hotkey), `startup.rs` (Run registry key), `window.rs` (monitor check, `WM_CLOSE` forwarding) | Phase 4–5B |
| `utils/` | `paths.rs` finds the config file location (`%APPDATA%\Chronos\config.toml`, or `CHRONOS_CONFIG`). `icon.rs` draws the clock icon used for the window and tray | Phase 4–5 |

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
  clipboard, links, system fonts, Wayland/X11, the web screen reader) are disabled. Its
  `system_fonts` feature only fills in missing characters, so Phase 3 uses fontique
  directly for choosing fonts.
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
- **Moving or resizing the window counts as an edit,** apart from sub-point DPI rounding.
  A normal start doesn't write the file. The exceptions are the very first run (which
  creates it) and the first time a window position is recorded.
- **Versioned.** `config_version = 1` is written at the top. A future layout change adds a
  migration in `manager.rs`. A file from a newer Chronos is still read for the values this
  version knows. Phase 5 added `[behaviour]` and window positions without a version bump:
  older files simply get the defaults for them.
- **No database.**

### Windows integration

- **Window behaviour goes through winit, not raw `SetWindowLongPtr`.** Always-on-top,
  borderless, fixed size, click-through, moving and edge resizing are all egui viewport
  commands that winit carries out. winit tracks the window's styles itself, and changing
  them behind its back would make its view and Windows' disagree. Its click-through
  already combines `WS_EX_TRANSPARENT` and `WS_EX_LAYERED` safely.
- **Only what winit lacks is native code,** all in `platform/windows/`:
  - **Tray icon, menu and hotkey.** One hidden window with its own window procedure owns
    them. It runs on the UI thread, so winit's message loop already delivers its messages:
    no extra thread, and it costs nothing until clicked. It queues a command and wakes
    egui, and the controller handles it in the next frame. It's a hidden *top-level*
    window rather than a message-only one, so it receives Explorer's `TaskbarCreated`
    broadcast and re-adds the icon if Explorer restarts.
  - **Launch at sign-in.** A `Run` registry value. The registry, not the config, is the
    source of truth.
  - **Monitor check.** At startup, a window placed less than 48 px onto any monitor's work
    area (e.g. its monitor was unplugged) is moved back on-screen, with a note under
    Settings → About.
- **Click-through always has a way out.** It's only switched on while the tray icon exists.
  If Windows refuses the icon, the option is disabled with an explanation, even if
  `click_through = true` was saved.
- **The `taskkill` freeze is fixed.** winit's hidden event-target window is a real
  top-level window that lets `WM_CLOSE` destroy it. `taskkill` (without `/F`), installers
  and similar tools send `WM_CLOSE` to every top-level window. If that window went first,
  winit lost its wake-ups and the app froze instead of exiting (1 in 5 debug runs).
  Chronos now subclasses that window to ignore `WM_CLOSE`, and its own tray window turns
  `WM_CLOSE` into a normal Quit, which saves settings. After the fix: 0 freezes in 10 runs.
- **Borderless resizing starts on mouse-down at an edge,** like a native frame, and that
  press can never also start a move. Moving waits for an actual drag, so clicks and the
  right-click menu still work.
- **A generated icon.** A clock face drawn in code (`utils/icon.rs`) is used for the
  window and the tray until Phase 7 adds a proper icon file.

### Known risks and framework limitations

| Risk | Impact | Mitigation |
|---|---|---|
| eframe/OpenGL idle memory | The < 30 MB RAM target may be tight: a GL context plus font atlas typically uses about 20–40 MB of working set | Measure in every phase and report the real numbers. Trim fonts and features |
| Per-element transparency | `SetLayeredWindowAttributes(LWA_ALPHA)` fades the *whole* window, text included | Use eframe's transparent framebuffer (per-pixel alpha via DWM) first. Fall back to layered-window alpha only if a driver breaks it |
| Click-through recovery | A click-through window gets no mouse input, so the user could lose control of it | Resolved in Phase 5: tray menu and global hotkey, and click-through only turns on while the tray icon exists |
| Tray and hotkeys under winit | winit owns the message loop and doesn't expose its window procedure | Resolved in Phase 5: a hidden top-level window with its own window procedure, on the same thread |
| Full LTO compiler crash | rustc 1.100.1 crashes inside LLVM building the Phase 5 code with full LTO | The release profile uses thin LTO. Retry full LTO on newer toolchains |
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
| 5 | 4.4 MB | ~92 MB, flat | 0 s over 30 s | Same as Phase 4: the tray icon, hotkey and hidden window add nothing measurable. Binary +0.3 MB for the new code and thin LTO (see Known issues) |
| 5B, desktop mode | 4.5 MB | ~63 MB | 0 s | No OpenGL. Most of the remainder is Direct3D 11 and the Intel driver (DirectComposition needs a D3D device) |
| 5B, Settings open | — | ~125–140 MB | — | eframe and OpenGL load while Settings is open |

**Phase 6** measured with `typeperf` (Windows performance counters, sampled every 5 s), so
private bytes, threads and handles are now included. "Private" is memory Chronos itself
allocated; working set also counts shared DLL pages.

| Phase 6, release build | Working set | Private | Average CPU (one core) | Threads |
|---|---|---|---|---|
| Desktop mode, seconds, **before** (GPU Direct3D device) | 57.3 MB | 56.5 MB | 0.169% | 4 |
| Desktop mode, seconds (WARP device) | 27.8 MB | 10.7 MB | 0.068% | 12 |
| Desktop mode, minutes only (WARP) | 26.2 MB | 9.7 MB | 0.000% over 2 min | 9 |
| Desktop mode, Settings open | ~96 MB | ~49 MB | 0.4% | 16 |
| Desktop mode, after closing Settings (5 open/close cycles) | ~60 MB | 35–36 MB, no growth | 0.057% | 11 |
| Window mode, seconds (eframe + OpenGL) | 89.8 MB | 52.5 MB | 0.393% | 7 |

Later the same day, after the PC had been asleep, both builds were measured again side by
side: WARP 0.20% CPU and 10.8 MB private, the GPU device **5.4%** CPU (peaks of 16.8%)
and 64.9 MB. CPU percentages vary with the machine's power state, so compare rows
measured together. A 30-minute run that included a real sleep/resume and five
open/close cycles of Settings showed no growth: private memory 28–30 MB, handles flat
at 304.

Window mode was confirmed to draw exactly once per second (trace log), so its higher cost
is eframe's per-frame work and the OpenGL driver, not extra wake-ups.

The tick itself adds no measurable memory: the working set stays flat while ticking.

The default desktop mode no longer uses OpenGL or the GPU at all, and stays far under the
30 MB target (about 10 MB private). The wgpu comparison planned earlier was therefore
dropped: it could only help window mode, the fallback, at the cost of a large new
dependency.

## Known issues

- **The exe isn't code-signed**, so SmartScreen warns on first run (see Installing). Signing
  needs a paid certificate. The clean-install test ran the lone exe from an empty folder
  with a fresh settings location on this PC, not on a freshly installed Windows.
- **Not validated on Windows 10.** The classic desktop layout is implemented from research
  but hasn't run on a Windows 10 machine. Changing the display resolution also hasn't been
  tested on screen (placement is recomputed every tick and unit-tested).
- **rustc 1.100.1 occasionally crashes** (`STATUS_ACCESS_VIOLATION`) during a release
  build. Running the build again succeeds; it isn't caused by Chronos's code.
- **The Settings window can lag a drag.** After moving the clock with the handle, an
  open Settings window shows the new position once the mouse passes over it.
- **Settings memory stays partly loaded.** After Settings has been opened once, the
  process keeps eframe's event loop and the OpenGL driver loaded: about 35 MB private
  (60 MB working set) instead of about 10 MB. It doesn't grow with further use. Freeing it
  would mean running Settings in a separate process; not worth it for 25 MB.
- **A graceful close while Settings is open closes only Settings.** `taskkill` without
  `/F` sends Settings the close request, and closing Settings never quits Chronos (by
  design). A second request quits it.
- **Full LTO crashes the compiler.** With the Phase 5 code, `lto = true` makes rustc
  1.100.1 crash inside LLVM (`STATUS_ILLEGAL_INSTRUCTION`) at `opt-level` `"z"` and `"s"`.
  Builds without LTO or with thin LTO work. Bisecting the new code (tray, `WM_CLOSE` guard,
  icon, monitor check) didn't isolate a single cause, so the release profile uses
  `lto = "thin"`. This is to be retried on newer toolchains and reported upstream if it
  persists.
- Release builds have no console, so log output is discarded. Phase 6 may add a log file.
- A change made in the last second before Windows signs out or shuts down may not be
  saved. Windows ends the process after `WM_ENDSESSION`, which doesn't run the normal exit
  path.
- The clock still has a taskbar button. Hiding it when the tray icon exists is a possible
  follow-up.
- Font weights for non-variable fonts snap to the nearest installed face (e.g. Arial has
  only Regular and Bold). egui can't synthesize bold or italic.
- Loading custom font files (not installed in Windows) isn't supported yet. It needs a
  file-open dialog.
- Weekday and month names are English only.
- **One windowless start was seen in Phase 4 testing.** The process was running but its
  window never appeared. It couldn't be reproduced in six further starts, including three
  first runs with no config file. It's being watched in Phase 6.
- A config file with repaired or unknown values is left as it is until the next change is
  saved. That save rewrites it in the current format, which drops unknown keys (including
  ones from a newer Chronos).

## Development phases

1. **Foundation**: Cargo project, eframe window, app state ✅
2. **Clock engine**: time/date retrieval, formatting, tick scheduling ✅
3. **Customization**: typography, colours, transparency, live preview ✅
4. **Persistence**: TOML config in `%APPDATA%\Chronos\config.toml` ✅
5. **Native Windows integration**: always-on-top, borderless, click-through, startup, tray ✅
   - **Revision 2: desktop-layer integration** (5A–5F): dock the clock into the desktop
     itself, behind applications and under the icons, with a fully transparent
     background. Design and research: [desktop-integration.md](desktop-integration.md).
     - 5A research ✅ (`examples/desktop_probe.rs`)
     - 5B desktop-layer integration ✅
     - 5D docking, monitors, margins and reposition mode ✅
     - 5E Explorer-restart recovery and reposition-handle behaviour ✅
     - 5F validation matrix ✅ (Windows 11; Windows 10 not available), including 5C's
       transparency checks over different wallpapers
6. **Optimization** ✅: Direct3D on the CPU (WARP) for the desktop clock, redraw on
   resume and time changes, sleep/resume and long-run tests (see Measurements)
7. **Packaging** ✅: generated icon, version details and manifest embedded in the exe,
   static C runtime, clean first-run test, install documentation, MIT license

## Privacy

Chronos makes no network connections and collects no data.

## License

[MIT](../LICENSE) © 2026 Vinayak Saxena.
