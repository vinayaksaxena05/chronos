# Desktop integration: Phase 5A research and proposal

Work order Revision 2 asks for Chronos to become part of the desktop: drawn over the
wallpaper, under the icons and behind every application, with a fully transparent
background and no effect on desktop interaction. This document records what was
investigated, what was measured on real hardware, and the proposed design for Phases
5B–5F. **Nothing in Chronos itself has changed yet.** The only code added is a research
probe (`examples/desktop_probe.rs`).

## 1. Summary

- **A desktop-layer window is feasible on this machine (Windows 11 build 26300) and
  meets every requirement that could be tested here.** The working combination is a
  child window of the desktop host whose content is a premultiplied-alpha
  **DirectComposition** surface.
- **It's the only combination that works on this build.** GDI-painted child windows
  (opaque or layered with per-pixel alpha) are not drawn at all on the 24H2+ desktop.
  An eframe/OpenGL window can't be placed there either (see §5).
- **Proposed architecture:** split Chronos into two surfaces.
  - **Desktop clock:** a small native window with DirectComposition content, text drawn
    with Direct2D/DirectWrite, ticking on a Win32 timer. There's no egui and no OpenGL on
    this surface.
  - **Settings window:** stays egui/eframe, and runs only while it's open.
- **Expected side benefit:** with no OpenGL context while idle, the working set should
  drop well below today's ~92 MB, which is mostly the OpenGL driver. That would serve
  Phase 6's under-30 MB goal. This is unmeasured until Phase 5B.
- **Biggest open risks:**
  - Windows 10 hasn't been tested (no machine available). The probe makes that a
    one-command check.
  - Explorer-restart recovery needs an Explorer restart to verify, which needs your
    go-ahead.
  - Running eframe on demand rather than for the whole session needs a short spike.

## 2. Current architecture (after Phase 5)

| Part | Today |
|---|---|
| Clock window | The eframe root viewport. Top-level, transparent via `DwmEnableBlurBehindWindow`, rendered with OpenGL (glow) |
| Behaviour | Always-on-top, borderless and click-through through winit viewport commands (`behaviour.rs`) |
| Settings | An immediate egui viewport (a second OS window with its own GL surface) |
| Native code | `platform/windows/`: tray, hotkey and `WM_CLOSE` handling (`tray.rs`), `Run` key (`startup.rs`), monitor check and winit guard (`window.rs`) |
| Event loop | winit's, owned by eframe for the life of the process |

## 3. What was measured

All tests ran on Windows 11 build 26300 (a post-24H2 build), with Intel integrated
graphics, a 3200×2000 desktop, and Chronos itself closed.

### 3.1 Window hierarchy

Running `desktop_probe dump` before any change:

```text
Progman  "Program Manager"  visible, 0,0-3200,2000
         ex-style 0x00200080 = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP
  └─ SHELLDLL_DefView        visible, full screen, ex-style WS_EX_LAYERED
       └─ SysListView32 "FolderView"   (the icons)
(no top-level WorkerW hosting SHELLDLL_DefView; the many top-level WorkerW
 windows present are hidden 232×64 stubs unrelated to the desktop)
```

After sending Progman the undocumented `0x052C` message, which all wallpaper engines use,
Explorer created a wallpaper `WorkerW` as a **child of Progman**, ordered after the icon
view:

```text
Progman
  ├─ SHELLDLL_DefView  → SysListView32   (icons, on top)
  └─ WorkerW           visible, full screen (wallpaper layer)
```

This is the **24H2+ layout**, and it differs from the classic layout that most WorkerW
write-ups describe. Windows 10 and Windows 11 before 24H2 use the classic layout:

```text
WorkerW (top-level)  └─ SHELLDLL_DefView → SysListView32
WorkerW (top-level, next in Z-order)     ← wallpaper; children drawn here
Progman (top-level)
```

### 3.2 Which windows actually appear on the 24H2+ desktop

Each probe placed a 360×140 test pattern on a fully transparent background. The pattern
was an opaque white bar, a 50% white bar and an anti-aliased ring. Results were checked
by screenshot. GDI screen reads (`GetPixel`) can't see this desktop at all: they return a
flat rgb(25,25,25) even over the wallpaper, so they couldn't be used.

| Parent | Window content | Visible? |
|---|---|---|
| Progman, below `SHELLDLL_DefView` | Plain GDI child, opaque red | **No** |
| Progman's `WorkerW` child | Plain GDI child, opaque red | **No** |
| Progman, below `SHELLDLL_DefView` | Layered child, `UpdateLayeredWindow` per-pixel alpha | **No** |
| Progman's `WorkerW` child | Layered child, `UpdateLayeredWindow` per-pixel alpha | **No** |
| Progman, below `SHELLDLL_DefView` | Plain child + **DirectComposition** premultiplied surface | **Yes** |
| Progman's `WorkerW` child | Plain child + **DirectComposition** premultiplied surface | **Yes** |

The likely reason: Progman has no redirection bitmap, so GDI content painted by child
windows has no surface for DWM to composite. DirectComposition visuals are composited
directly, as are Explorer's own icon view and 24H2-era wallpaper engines. This also rules
out the colour-key fallback (`LWA_COLORKEY`), which is GDI too.

### 3.3 Behaviour of the DirectComposition child (Progman, below the icon view)

| Work-order test | Result on this machine |
|---|---|
| Clock appears on the desktop | ✅ Pattern drawn over the wallpaper |
| Fully transparent background | ✅ Wallpaper visible all around; no box, border, shadow or black fill |
| Independent alpha | ✅ The 50% bar is genuinely translucent; the opaque bar is solid; anti-aliased edges are clean |
| Icons above the clock | ✅ Icon images and labels draw on top of the pattern |
| Icons remain clickable | ✅ Clicking an icon label over the pattern selected the icon |
| Desktop receives clicks | ✅ Clicking empty desktop over the pattern deselected the icon |
| Application covers the clock | ✅ A maximised Explorer window hid it completely |
| Clock reappears when the app is minimised | ✅ |
| Right-click menu, drag-select, icon drag | ⏳ Not testable with my input permissions. Expected to work, since input goes to the icon view |
| Explorer restart | ⏳ Needs your go-ahead to restart Explorer |
| Windows 10 / 11 pre-24H2 | ⏳ No machine available; run the probe (§9) |

## 4. Desktop-host strategy

**Discover the host from the window structure, never from the Windows version number or
saved HWNDs.**

1. Find `Progman` (`FindWindowW("Progman")`). This is the same window
   `GetShellWindow()` returns.
2. Send it `0x052C` with `SendMessageTimeoutW` (1 s timeout, so a hung Explorer can't
   freeze Chronos). This is undocumented but has been stable from Windows 8 to 26300, and
   it's harmless: Explorer creates its wallpaper `WorkerW` if it isn't already there.
3. Find which window contains `SHELLDLL_DefView`:
   - **Progman itself (24H2+ layout):** host = Progman. Create the clock as its child and
     place it directly below `SHELLDLL_DefView` in the child Z-order
     (`SetWindowPos(clock, defview, …)`). This sits above the wallpaper `WorkerW`, below
     the icons, and doesn't depend on the `WorkerW` existing.
   - **A top-level WorkerW (classic layout):** host = the next top-level `WorkerW` after it
     (`FindWindowExW(NULL, owner, "WorkerW", NULL)`), the wallpaper layer. Create the clock
     as a child of that.
   - **Neither:** desktop mode is unavailable. Fall back to window mode **with a visible
     explanation** in Settings and the tray tooltip, never silently.
4. Coordinates: the host covers the virtual screen, so child position = screen position −
   host origin, in physical pixels.

**Z-order needs no special handling.** As a child of the desktop host, the clock is behind
every top-level window by construction. There's no `WS_EX_TOPMOST` and no `HWND_BOTTOM`
juggling, which the work order forbids.

**Recovery (§8 of the work order), event-driven with no polling loop:**

- **Explorer restart:** the tray window already receives the `TaskbarCreated` broadcast,
  which Explorer sends after restarting. On it, run discovery again and recreate the
  desktop window and its composition target. Our window dies with the old Progman, so
  there's no risk of duplicates.
- **Host destroyed without that broadcast:** the clock already wakes once per second (or
  minute). Each tick checks `IsWindow(host)` and `GetParent(clock) == host`, which costs
  nothing noticeable. On failure, retry discovery with backoff (1 s, 2 s, 4 s … capped at
  60 s), then show "desktop unavailable" in Settings.
- **Display changes:** `WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE` (work area) and
  `WM_DPICHANGED` on our own window trigger a re-layout.

## 5. Transparent rendering

**Why the current renderer can't be moved onto the desktop:**

- **eframe can't create child windows.** egui's `ViewportBuilder` has no parent-window
  option.
- **Reparenting the eframe window behind winit's back gets undone.** winit rewrites
  `GWL_STYLE`/`GWL_EXSTYLE` wholesale from its own flags whenever any window flag changes
  (`window_state.rs`, `apply_diff`), so `WS_CHILD` would be stripped.
- **winit's transparency only works for top-level windows.** It uses
  `DwmEnableBlurBehindWindow`, which doesn't apply to child windows.
- **OpenGL content on a no-redirection-bitmap parent** would need the same composition
  path that GDI lacks (§3.2), so it's very likely invisible.

**Proposed: DirectComposition plus Direct2D/DirectWrite.**

- **Surface:** a D3D11 device (BGRA support) → `IDCompositionDevice` →
  `CreateTargetForHwnd(clock, topmost)` → visual → an `IDCompositionSurface` in
  `B8G8R8A8` with `DXGI_ALPHA_MODE_PREMULTIPLIED`. This is the exact chain the probe
  verified.
- **Drawing:** each tick, `BeginDraw` the surface, wrap it as a Direct2D bitmap target,
  clear to fully transparent (0,0,0,0), and draw the time and date with DirectWrite at
  their colour × opacity. Then `EndDraw` and `Commit`. The background alpha is literally 0,
  so there's nothing to get wrong.
- **Text:** grayscale anti-aliasing. ClearType needs an opaque background, so it can't be
  used on transparent text.
- **Fonts:** DirectWrite opens installed fonts by family name and handles weights and
  variable fonts natively. fontique stays for the settings window's font list.
- **Cost:** one small GPU texture redrawn once per second (or minute), with no OpenGL
  context, no egui frame and no font atlas. The DirectComposition objects need about a
  few MB.

**Alternative considered:** keep egui's text pipeline and blit its glyph atlas into the
surface on the CPU. It's more custom code, and it still needs DirectComposition to put
pixels on screen. Not recommended.

**Window mode (fallback)** keeps today's eframe renderer, including its optional
translucent background.

## 6. Desktop icons and input

- **Input works by design.** The icon view (`SHELLDLL_DefView`) is above the clock and
  covers the whole desktop, so every mouse event lands on Explorer, as measured in §3.3.
  Chronos never sees desktop clicks, so it needs no `WS_EX_TRANSPARENT` and has no
  hit-testing to get wrong.
- **Reposition mode is a separate, temporary surface.** Entered from Settings, the tray
  menu or the hotkey, it shows a small top-level interactive window exactly over the clock
  (an outline plus a "drag to move" hint). It follows the mouse and snaps to anchors.
  Enter, Esc, "Done" in Settings or the tray menu ends it, and it also times out after
  2 minutes. On exit the position is saved and the overlay is destroyed. The desktop clock
  itself never becomes interactive.
- **Click-through settings:** in desktop mode, click-through is inherent and the
  setting is shown as "always on". In window mode it works as in Phase 5.

## 7. Windows 10 and 11 compatibility

| Windows | Desktop layout | Host |
|---|---|---|
| 10 (all), 11 21H2–23H2 | Classic: icons in a top-level WorkerW; wallpaper in the next top-level WorkerW | Wallpaper WorkerW |
| 11 24H2 and later (verified on 26300) | Progman holds the icon view and the wallpaper WorkerW as children; Progman has `WS_EX_NOREDIRECTIONBITMAP` | Progman, below `SHELLDLL_DefView` |

- **Detection is structural** (where `SHELLDLL_DefView` lives), so future builds that
  keep either layout work without version checks.
- **DirectComposition on child windows on Windows 10:** the probe confirms it on 26300.
  The classic layout doesn't need a no-redirection parent, but DirectComposition is used
  there too, for one consistent rendering path. Run the probe on Windows 10 to confirm (§9).
- **Unsupported shells:** Explorer replacements, some "Show desktop" tools, RDP sessions
  with Explorer not running, and Windows 11 builds that change the layout again. All are
  detected (no host found), and Chronos falls back to window mode with a clear message.
- **App manifest:** the probe needed a Windows 8+ `supportedOS` manifest for layered
  child windows. The DirectComposition path doesn't use layered windows, so Chronos may
  not need one. Phase 7 will add a manifest anyway (icon, version info), declaring
  Windows 10/11 and per-monitor-v2 DPI awareness.

## 8. Limitations of eframe/egui that need native code

| Need | eframe/egui | Native API |
|---|---|---|
| Child window of the desktop host | No parent-window option; winit overwrites styles | `CreateWindowExW(WS_CHILD, parent=host)` |
| Transparency on a child window | `with_transparent` is top-level only (DWM blur-behind) | DirectComposition premultiplied surface |
| Drawing into the desktop layer | OpenGL/GDI content isn't composited there on 24H2+ | Direct2D/DirectWrite on the DirectComposition surface |
| Monitors, work areas, per-monitor DPI | Only the current monitor's size | `EnumDisplayMonitors`, `GetMonitorInfoW`, `GetDpiForMonitor` |
| Explorer restart | None | `TaskbarCreated` (already handled by the tray window) |
| Display changes | Partial | `WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE`, `WM_DPICHANGED` |
| Ticking without egui | egui repaint scheduling | `SetTimer`, one tick per second or minute |

## 9. Reproducing the research

```powershell
cargo run --example desktop_probe                                     # read-only hierarchy dump
cargo run --example desktop_probe -- attach 20 1400 900 progman dcomp # the working variant, 20 s
cargo run --example desktop_probe -- attach 20 1400 900 workerw dcomp # alternative 24H2 host
cargo run --example desktop_probe -- attach 20 1400 900 progman layered   # the GDI variants
cargo run --example desktop_probe -- attach 20 1400 900 progman opaque    # that don't show
```

`attach` sends `0x052C` (creating Explorer's wallpaper `WorkerW` until Explorer restarts,
which is harmless), shows the pattern for the given number of seconds at the given screen
pixel position, then destroys it. On the classic (Windows 10) layout, `progman` and
`workerw` both mean "the classic wallpaper WorkerW".

## 10. Proposed changes for Phases 5B–5F

**New or changed modules, following §6.3 of the work order:**

| File | Purpose |
|---|---|
| `src/platform/windows/desktop_host.rs` | Host discovery (both layouts), the `0x052C` request, Z-order placement, validity checks, recovery with backoff |
| `src/platform/windows/transparency.rs` | The D3D11 device, DirectComposition target, visual and premultiplied surface; Direct2D/DirectWrite drawing of the time and date |
| `src/platform/windows/monitors.rs` | Monitor enumeration, stable monitor IDs (device name plus a device-interface fallback), work areas, per-monitor DPI, primary monitor |
| `src/platform/windows/positioning.rs` | Converts a dock anchor, margins, monitor and DPI into host-relative pixels |
| `src/platform/windows/click_through.rs` | Interaction modes: desktop (inherently pass-through), reposition overlay, window mode |
| `src/platform/windows/window.rs` | The desktop clock window (class, window procedure, timer, display-change messages) |
| `src/platform/windows/tray.rs` | Adds "Reposition clock" and passes `TaskbarCreated` to host recovery |
| `src/settings/model.rs` | `DesktopSettings`, `DockPosition` |
| `src/settings/docking.rs` (new, in the library) | Pure, unit-tested geometry: anchor + margins + work area + clock size → position; snapping to the nearest anchor |
| `src/app.rs`, `src/main.rs` | The new lifecycle: a Win32 message loop with the desktop clock; eframe launched on demand for Settings (or window mode) |
| `src/ui/desktop_panel.rs` (new) | The Desktop settings section: mode, monitor, dock position, margins, snapping, reposition |
| `docs/DEVELOPMENT.md`, this document | Architecture, the validation matrix and its results |

**Settings model:** I propose implementing the work order's `DesktopSettings` with three
adjustments, for your review:

- **`interaction_mode`** (reposition mode) is runtime state, not a saved setting. Saving
  it would reopen Chronos in reposition mode after a crash.
- **`background_transparent`** is always true in desktop mode, so it isn't stored.
  `appearance.window_opacity` keeps applying in window mode.
- **`custom_x`/`custom_y`** are stored relative to the chosen monitor's work area, in
  logical pixels, so they survive resolution and DPI changes. Positions saved by Phase 5
  are migrated: `config_version` becomes 2, with a migration in `manager.rs`.

**Application lifecycle:** today eframe owns the process. Proposed:

- **Desktop mode:** a plain Win32 message loop with the tray window and the desktop clock
  window, plus a `SetTimer` tick. No eframe.
- **Opening Settings:** calls `eframe::run_native` with `run_and_return = true`. On
  Windows, winit can run its event loop again after returning, and our windows keep
  receiving messages because winit's loop dispatches every window on the thread. Closing
  Settings returns to our loop and frees the OpenGL context.
- **Window mode** (the fallback) runs today's eframe app.
- **Risk:** re-running eframe more than once per process is the point to prove first in
  Phase 5B (a 30-minute spike). If it fails, the fallback is to keep eframe running with
  the settings window hidden, at today's memory cost.

**Validation:** the work order's §11 matrix is run in 5F on this machine. Explorer restart
and monitor tests need your go-ahead, since they disrupt the desktop. Windows 10 needs a
Windows 10 machine or VM. Rows that can't be run will be reported as not run, not passed.

## 11. Open questions for review

1. **Approve the two-surface architecture?** That's a native DirectComposition desktop
   clock, with eframe kept for Settings and window mode.
2. **Direct2D/DirectWrite for the desktop text** (recommended), or reproduce egui's
   rendering in software?
3. **Is a Windows 10 machine or VM available** for the probe and the final validation?
4. **May Phase 5E/5F restart Explorer** (`taskkill /f /im explorer.exe` followed by
   `start explorer`) to test recovery? It briefly removes the taskbar and desktop icons.
5. **The `DesktopSettings` adjustments in §10:** `interaction_mode` not saved,
   `background_transparent` implied, and positions stored relative to the monitor.

The two-surface architecture was approved, and Phase 5B went ahead with
Direct2D/DirectWrite. Questions 3–5 are still open.

## 12. Phase 5B results

**Lifecycle spike** (`examples/lifecycle_spike.rs`): our own Win32 loop and a 250 ms timer
ran beside eframe started twice with `run_and_return`.

| Stage | Timer ticks (expected) | Working set |
|---|---|---|
| Own loop only | 19 (20) | ~11 MB |
| eframe run #1 | 16 (16) | ~87 MB |
| Own loop after #1 | 20 (20) | ~54 MB |
| eframe run #2 | 15 (16) | ~87 MB |
| Own loop after #2 | 19 (20) | ~54 MB |

`run_native` returned normally both times. Our windows keep receiving messages while
eframe runs, because winit's loop dispatches every window on the thread.

**Implemented:**

- **`desktop_host.rs`:** structural discovery of both layouts and the `0x052C` request
  (with a 1 s `SMTO_ABORTIFHUNG` timeout), plus validity checks.
- **`desktop_window.rs`:**
  - The clock is a disabled `WS_CHILD` of the host, placed directly below
    `SHELLDLL_DefView` on 24H2+.
  - It ticks on one-shot timers (clock tick and debounced save).
  - Timer events go to a handler, which can return "busy" to be retried after 50 ms.
- **`transparency.rs`:**
  - A D3D11 device feeds a DirectComposition target, visual and premultiplied
    `B8G8R8A8` surface.
  - Each draw clears the surface to alpha 0, then draws the time and date with
    DirectWrite (grayscale anti-aliasing) in their own colour and opacity.
  - Text that doesn't fit shrinks to fit, with hysteresis.
- **`desktop.rs`:** the desktop-mode controller and the on-demand settings app, which
  borrows the controller's state so edits redraw the clock live.
- **`main.rs`:** runs desktop or window mode and switches between them in-process. A
  desktop-mode failure falls back to window mode, with the reason shown in Settings →
  Desktop (plus a **Try again** button) and in About.
- **Per-monitor-v2 DPI awareness** is set at startup, before any window exists.

**Verified on Windows 11 build 26300** (release build, test config):

| Check | Result |
|---|---|
| Clock appears on the desktop, transparent | ✅ Only the text is drawn; the wallpaper shows right up to the glyphs |
| Text quality | ✅ Crisp grayscale-anti-aliased Arial |
| Application covers it | ✅ A maximised Explorer window hid it completely; it reappeared when minimised |
| Ticks once per second | ✅ |
| Tray → Settings (via `examples/tray_click.rs`, which posts the tray's own click message) | ✅ Settings opened |
| Live update from Settings | ✅ 12-hour format applied instantly |
| Text opacity is independent | ✅ Time at 45% became translucent while the date stayed at 75% |
| Background settings in desktop mode | ✅ Disabled, with an explanation |
| Switch desktop → window → desktop | ✅ Each switch saved the settings and started the other mode |
| Fallback when the desktop is unavailable | ✅ Window mode, with the reason and Try again; a retry fails cleanly again (simulated with the debug-only `CHRONOS_SIMULATE_NO_DESKTOP`) |
| Graceful `taskkill` | ✅ Window mode 6/6. In desktop mode it closes Settings if open, otherwise quits |
| Desktop icons over the clock, clicks reaching icons | ✅ in 5A with the same window structure; the 5B clock is placed the same way |

**Bug found and fixed:** after Settings or window mode had run, winit's hidden window
exists in desktop mode too. A graceful `taskkill` could deliver its single `WM_CLOSE`
there, where the Phase 5 guard ignored it, and Chronos kept running. The guard now
forwards `WM_CLOSE` to the tray window, which quits cleanly. Settings also installs the
guard, so the hidden window is never left unguarded.

**Memory:**

| State | Working set |
|---|---|
| Desktop mode, never opened Settings | ~63 MB |
| Settings open | ~125–140 MB |
| Desktop mode after Settings closed | ~85–90 MB |

The remaining cost is Direct3D 11 and the Intel driver, and Phase 6 will look at both.
Windows 10 is still untested.

## 13. Phase 5D results

**Settings** (`[desktop]`): `dock_position` (nine anchors or `custom`), `monitor` (Windows
device name such as `\\.\DISPLAY2`; omitted means the primary), `margin_x` / `margin_y`
(0–400 logical pixels), `custom_x` / `custom_y` (offset from the monitor's work area, in
logical pixels) and `snap_to_edges`. Old config files load unchanged: every new value has
a default (top right of the primary monitor, 32 px margins, snapping on).

**Placement** (`settings/docking.rs`, pure and unit-tested): the clock is placed in the
chosen monitor's *work area*, so it never sits under the taskbar. Sizes, margins and
custom offsets are logical and scaled by that monitor's DPI. Every result is clamped into
the work area, so a position saved on a bigger monitor can't put the clock off-screen.
Nothing assumes a screen size or a single monitor.

**Following changes:** a desktop child window isn't sent display or work-area changes,
so the controller re-computes the placement on every clock tick (one
`EnumDisplayMonitors` call, microseconds) and moves the clock only if the result
changed. This covers resolution and scaling changes, the taskbar moving or auto-hiding,
and monitors being connected or disconnected. A disconnected monitor's name is kept: the
clock uses the primary meanwhile and goes back when it reappears.

**Reposition mode:** the clock itself stays a disabled child under the icons. Moving it
shows a separate handle: a top-level, layered, *temporarily* topmost tool window over
the clock, tinted with the system highlight colour and labelled with instructions. Its
whole area reports `HTCAPTION`, so Windows runs the drag natively. Each `WM_MOVE` moves
the clock with it. On drop (`WM_EXITSIZEMOVE`) the controller picks the monitor nearest
the clock's centre and snaps to the nearest anchor within 40 logical pixels (if
snapping is on), or else stores a custom offset. Double-click, right-click, Enter or Esc
removes the handle. It's opened from the tray menu (**Move clock…**, desktop mode only)
or Settings → Desktop. This is the only topmost window Chronos creates in desktop mode,
and it exists only while the user is moving the clock.

**Verified on Windows 11 build 26300** (release build, test config, one 3200 × 2000
monitor at 175%):

| Check | Result |
|---|---|
| Default placement | ✅ Top right, 32 px margins scaled to 56 px |
| Choosing a dock position in Settings | ✅ Bottom centre: the clock moved instantly |
| Move clock… | ✅ The tinted handle appeared over the clock, with its instructions |
| Dragging the handle | ✅ The clock followed it; the drop was saved as `custom` (538, 573) |
| Esc on the handle | ✅ The handle closed; the clock stayed; Settings showed "Custom" with the margins disabled |
| Docking again from Settings | ✅ Top right restored |
| Log | ✅ No warnings or errors |

Snapping, multi-monitor choice and DPI scaling are covered by unit tests with a
two-monitor, mixed-DPI layout. They weren't tested on real hardware: this machine has one
monitor.

## 14. Phase 5E results

**Explorer-restart recovery:**

- **Trigger:** Explorer's `TaskbarCreated` broadcast, which the tray window already
  handled (to restore the tray icon). It now also queues `ReattachDesktop`. A clock tick
  that finds the clock detached does the same, for a desktop lost without a restart.
- **Re-attaching:** discovery runs again and a new clock window and composition target
  are created. Everything happens outside the clock window's own message handling, so the
  old window is never freed while it's running code.
- **Backoff:** Explorer announces its taskbar before its desktop is always complete, so a
  failed attempt is retried after 1 s, 2 s, 4 s … up to 60 s, using a timer on the tray
  window. The tray window survives the restart; the clock window doesn't.
- **While waiting:** Settings → Desktop shows that the clock is reconnecting.

**Bug found and fixed (from Phase 5):** the first restart test failed silently. Explorer
delivers `TaskbarCreated`, and the tray icon's own callbacks, as *sent* messages.
`GetMessageW` runs those inside its wait without returning, and desktop mode's loop only
looked at queued commands after `GetMessageW` returned. With the clock window gone,
nothing else arrived, so the command sat unread. The same flaw could delay a real tray
click until the next clock tick (up to a minute with seconds hidden). Fix, in the shared
code: queueing a command now posts a `WM_NULL` wake-up to the tray window whenever no egui
window is running.

While investigating, we also found that on build 26300 the clock window vanishes with the
old desktop **without** receiving `WM_DESTROY`. Nothing that relies on the clock window's
own messages can detect the loss.

**Reposition handle:**

- The tray item toggles between **Move clock…** and **Finish moving**.
- The handle closes itself after 2 minutes without a drag, so a forgotten one never stays
  on top of everything.
- `WM_CLOSE` on the handle (for example `taskkill` without `/F`) finishes cleanly. Before
  this fix it destroyed the handle behind the controller's back and left the tray menu
  saying "Finish moving".

No reposition hotkey was added. The existing hotkey is window mode's click-through
shortcut, and a second one would need a new setting.

**Verified on Windows 11 build 26300** (release build, test config):

| Check | Result |
|---|---|
| `taskkill /f /im explorer.exe`, then `explorer.exe` | ✅ "Explorer announced a new taskbar; tray icon restored: true", then "desktop clock re-attached", first try, within 15 s |
| Clock on the new desktop | ✅ Seen on screen, in its docked position |
| Tray after the restart | ✅ A tray click opens Settings; Desktop tab shows no reconnecting warning |
| Re-attach while Explorer is still down | ✅ Retries at 1 s, 2 s, 4 s, then attached (seen in an intermediate build) |
| Handle left alone | ✅ Present at ~102 s, gone at ~125 s |
| Graceful close request while the handle is up | ✅ Handle finished cleanly; the next requests closed Settings, then quit |
| Log | ✅ No warnings or errors outside the restart itself |

## 15. Phase 5F: validation matrix

The work order's validation table, run on Windows 11 build 26300 (one 3200 × 2000
monitor at 175%, release build, test config). "You" means the user checked it by hand:
the automation used here can only left-click the desktop.

| # | Test | Expected result | Result | How it was checked |
|---|---|---|---|---|
| 1 | Open desktop | Clock appears on desktop | ✅ | Screenshot; zoomed into the whole clock area: only text, no box or tint |
| 2 | Open browser | Browser covers clock | ✅ | A separate Edge window (throwaway profile) hid the part of the clock it overlapped |
| 3 | Open full-screen application | Clock does not cover application | ✅ | Edge started with `--start-fullscreen`: nothing of the clock showed |
| 4 | Minimize application | Clock becomes visible again | ✅ | Maximised File Explorer window minimised; clock reappeared |
| 5 | Click desktop icon | Icon remains interactive | ✅ | Clicked an icon lying over the clock's digits: it was selected |
| 6 | Right-click desktop | Context menu works | ✅ | You |
| 7 | Drag desktop icons | Normal interaction works | ✅ | You |
| 8 | Change wallpaper | No opaque rectangle appears | ✅ after a fix | You. First run: the clock **disappeared** (see below). Fixed build: clock stayed visible, no box |
| 9 | Change clock font | Clock updates immediately | ✅ | Courier New → Algerian in Settings; the desktop clock changed at once |
| 10 | Change text opacity | Only text opacity changes | ✅ | Time to 16%: time faded, date stayed at 75%, no background appeared |
| 11 | Restart Chronos | Position is restored | ✅ | Custom position saved as 548 logical px; reattached at 959 px (× 1.75) |
| 12 | Restart Explorer | Clock recovers | ✅ | Phase 5E: clock and tray icon back on the first try |
| 13 | Disconnect selected monitor | Clock moves to primary monitor | ✅ simulated | One monitor here: config pointed at `\\.\DISPLAY9`. Clock on the primary; Settings says "not connected; using the primary". Exposed a bug (below) |
| 14 | Change display resolution | Clock maintains valid placement | ⚠️ not tested on screen | Placement is recomputed on every tick and clamped into the work area (unit-tested). Changing the resolution wasn't approved for this run |
| 15 | Enable click-through | Desktop interaction remains unaffected | ✅ | Desktop mode is click-through by construction: test 5's click went to the icon, not the clock. Window mode's click-through is unchanged since Phase 5 |
| 16 | Enter reposition mode | Clock can be moved | ✅ | Move clock… → dragged → Esc; saved as a custom position |
| — | Windows 10 | All of the above | ❌ not run | No Windows 10 machine or VM available |

### Problems found and fixed in 5F

1. **A wallpaper change hid the clock.**
   - **Cause:** changing the wallpaper made Explorer create a new wallpaper `WorkerW`
     directly below the icon view, so above the clock. The clock was placed below the
     icon view only once, when it attached.
   - **Fix:** an out-of-context `EVENT_OBJECT_REORDER` hook on Explorer's process
     (`SetWinEventHook`). It's delivered through our message loop, with no polling. When
     the host's children are reordered and the clock is no longer directly below the
     icon view, it's put back.
   - **Verified:** after the fix, a wallpaper change logged "the desktop was reordered;
     putting the clock back below the icons". The probe then showed the order icon view,
     clock, new `WorkerW`.
2. **The chosen monitor was dropped when the config file loaded.**
   - **Cause:** the loader's list of known settings is generated from a settings object
     with every optional value filled in. Phase 5D's `desktop.monitor` was missing from
     it, so a saved monitor was reported as an unknown setting and ignored on the next
     start.
   - **Fix:** fill it in. A round-trip test for all `[desktop]` values now guards it.

### Unsupported shell configurations

These fall back to window mode with the reason shown in Settings → Desktop. Nothing falls
back silently (see §7):

- Explorer replacements (any shell without `Progman` / `SHELLDLL_DefView`).
- Sessions where Explorer isn't running (for example some RDP or kiosk setups).
- A future Windows desktop layout that matches neither known layout.

Tools that change the desktop's window order may be undone by the reorder hook, which
keeps the clock directly below the icon view on the 24H2+ layout.

### Architecture after Revision 2

```mermaid
flowchart TB
    main["main.rs: mode loop"] -->|desktop_mode on| desk["desktop.rs: Win32 message loop"]
    main -->|off, or desktop unavailable| win["app.rs: eframe window mode"]
    desk --> tray["tray.rs: tray icon, menu, TaskbarCreated"]
    desk --> clock["desktop_window.rs: clock child window + reorder hook"]
    desk -.->|on demand| settings["eframe Settings window"]
    clock --> host["desktop_host.rs: finds Progman / WorkerW"]
    clock --> comp["transparency.rs: DirectComposition + Direct2D/DirectWrite"]
    desk --> dock["settings/docking.rs: placement and snapping"]
```

Window stacking on the 24H2+ layout, top to bottom: application windows, then (inside
`Progman`) `SHELLDLL_DefView` with the icons, then the Chronos clock, then the wallpaper
`WorkerW`. The reposition handle is the only top-level Chronos window in desktop mode,
and it exists only while the user is moving the clock.
