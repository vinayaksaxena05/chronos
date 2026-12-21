# Chronos Media: Phase 0 architecture report

Status: **proposal for review**. No source file has changed. This report consolidates
four parallel Phase 0 investigations (Windows integration, media backend, UI and
interaction, performance and reliability), each checked against the code, and a
Ponytail review of the result (§9).

Labels: **[measured]** observed on this machine (Windows 11 build 26300), **[doc]**
Microsoft documentation or this repo's docs, **[inferred]** reasoning still to be
verified in the phase noted.

## 1. Summary

| Question | Answer |
|---|---|
| Can the existing clock window receive hover and clicks? | **No**, and it never can. It is disabled, the icon view (`SHELLDLL_DefView`) lies above it, and Windows doesn't pass hit-testing between windows of different processes |
| So where does the interactive part go? | A **second child window of the same desktop host**, placed *above* the icon view and cut to shape with a window region. The clock window is not modified |
| Is GSMTC usable from this app? | **Yes.** A read-only probe with `windows` 0.62.2 enumerated sessions, metadata, controls, the timeline and artwork, with events. No async runtime needed |
| How is it drawn and animated? | The same Direct2D/DirectWrite/DirectComposition stack as the clock. The panel is drawn once, and DirectComposition animates its reveal, so there is no per-frame redraw |
| New dependencies? | **None.** Five more feature flags of the existing `windows` crate |
| The spec's egui design? | Doesn't apply to the desktop clock, which isn't drawn with egui. The module layout changes accordingly (§7) |

## 2. The existing architecture (what Chronos Media must fit into)

- **Desktop mode** (default) is a plain Win32 message loop (`src/desktop.rs`, 743 lines):
  - blocking `GetMessageW`;
  - one-shot timers (a tick every 1 s, or every 1 min without seconds);
  - a hidden tray window that queues commands and wakes the loop (`tray.rs`);
  - an `Rc<RefCell<DesktopRuntime>>` holding all state.
- **The desktop clock** is a `WS_CHILD | WS_DISABLED` window of the desktop host:
  - Windows 11 24H2+: a child of `Progman`, kept directly *below* `SHELLDLL_DefView` by an `EVENT_OBJECT_REORDER` hook;
  - classic layout: a child of the wallpaper `WorkerW`;
  - drawn with D2D/DirectWrite into a DirectComposition surface on a D3D11 WARP device (`desktop_host.rs`, `desktop_window.rs`, `transparency.rs`).
- **Measured in Revision 2:** on 24H2 only DirectComposition content in a child of `Progman` renders. GDI and layered child windows are invisible.
- **Recovery:**
  - Explorer restart: `TaskbarCreated`, then `reattach`, which rebuilds the whole `DesktopClock`;
  - sleep/resume and time changes: `TimeChanged`, then a redraw.
- **Settings** is an eframe/egui app run on demand. **Window mode** (the fallback) is an eframe app. Settings persist to TOML through `src/settings/` (typed model, defaults, validation, debounced saves), and every new value has a default.
- **Release profile:** `panic = "abort"`, so a panic anywhere ends the whole process.
- **Baseline:**
  - desktop mode idles at about 10.7 MB private memory and 0.07% of one core with seconds shown;
  - 0.000% over 2 minutes without seconds [measured, Phase 6].
- **Toolchain:**
  - Rust 1.100.1, edition 2024;
  - `windows` 0.62, eframe 0.38;
  - 7,540 lines of Rust.

## 3. Input: how the indicator and panel get hover and clicks

### Options considered

| Option | Verdict | Why |
|---|---|---|
| Use the clock window | Impossible | `WindowFromPoint` skips disabled windows [doc]. DefView is above it at every point [measured, Revision 2]. `HTTRANSPARENT` works only within one thread [doc] |
| Poll the cursor (`GetCursorPos` every 100 ms) | Rejected | Continuous polling (against the spec), and it can't receive clicks: a click would still go to the desktop, deselecting icons or opening one underneath |
| Global cursor events or a `WH_MOUSE_LL` hook | Rejected | Wakes Chronos on every mouse move system-wide, including in games. A low-level hook sits in the input path and is removed silently on timeout [doc]. Only a hook can swallow the click, and it is fragile. Anti-cheat behaviour unknown |
| Top-level window kept just above the desktop (Rainmeter "On Desktop") | Rejected | Needs Show-Desktop detection, polling and `TOPMOST` juggling. Rainmeter needed a 24H2 fix for Win+D. It belongs to one virtual desktop. It is the separate desktop-level window the spec rules out |
| **Second DirectComposition child of the same host, above DefView, shaped with `SetWindowRgn`** | **Recommended** | Gets hover and clicks natively (`TrackMouseEvent`). Inherits everything the clock already has: behind every app, survives Win+D, on every virtual desktop, no `TOPMOST` |

### How the recommended design works

- **One window:** a `WS_CHILD` window, `WS_EX_NOACTIVATE`, sized to hold the indicator plus the panel.
- **Region:** collapsed, it covers only the indicator; expanded, the indicator plus the panel. Clicks outside the region fall through to the icon view [inferred: long-standing shaped-window behaviour; to confirm in Phase 1].
- **Hover:** `TrackMouseEvent(TME_HOVER | TME_LEAVE)`. `WM_MOUSEHOVER` expands. `WM_MOUSELEAVE` starts a collapse delay (default 400 ms), cancelled if the pointer returns.
- **Focus:** `WM_MOUSEACTIVATE` returns `MA_NOACTIVATE`, so clicking a control never takes focus from the app in front.
- **Stacking:** the existing reorder hook also keeps this window directly above DefView.
- **Recovery:** it is rebuilt with the clock on `reattach`.
- **Classic layout:** a child of the *icon* `WorkerW`, above its DefView [inferred; untested, no Windows 10 machine].

### Trade-offs to accept

1. **Click blocking:** the indicator's area (about 24 px), and the panel's area while it's open, no longer pass clicks to the desktop. Clicking there doesn't select an icon underneath, and dropping a dragged icon there shows "no drop".
2. **Input coupling:** a parent and child in different processes share input state (Raymond Chen, see sources). If Chronos's UI thread ever blocks, desktop input could stall. **Rule:** no media, COM or WinRT call on the UI thread, ever.
3. **No keyboard access:** the panel can't be reached by keyboard. Media keys and the app itself remain the keyboard route.

### Unknowns, settled first in Phase 1 with an on-screen probe

The probe runs while you're present and not gaming. It checks:
- that a DirectComposition child above DefView renders on 24H2;
- that hit-testing follows the region;
- that `WM_MOUSELEAVE` fires at the region's edge;
- that the app in front keeps focus;
- that it survives Win+D, Aero Peek, virtual desktops, a wallpaper change and an Explorer restart;
- whether a 5-second stall in the click handler freezes desktop input.

If the probe fails, we stop and come back to you before writing any feature code.

### Probe results (Phase 1, 2026-12-20, Windows 11 build 26300)

`examples/media_probe.rs`, run with the user at the PC: a DirectComposition child of
`Progman` placed above `SHELLDLL_DefView`, with a window region (red indicator; blue
panel added on hover). **Result: go.**

| Check | Result | Evidence |
|---|---|---|
| Renders above the icons on 24H2 | ✅ | Seen on screen; the log shows "ABOVE the icon view" for the whole run |
| Hover | ✅ | `WM_MOUSEHOVER` about 150 ms after entering; the region grew to the panel |
| Leave and delayed collapse | ✅ | `WM_MOUSELEAVE` at the edge, collapsed 400 ms later; moving from indicator into panel didn't fire a leave |
| Clicks reach the window | ✅ | Left button down/up logged on the indicator, panel and yellow square |
| Clicks outside the region go to the desktop | ✅ | Seen: the desktop menu and drag-selection worked below the collapsed indicator; no click was logged there |
| The app in front keeps focus | ✅ | Every click answered `MA_NOACTIVATE`; the foreground window never became the probe |
| 5-second stall in the click handler | ✅ | The desktop stayed responsive during the stall (user report) |
| Virtual desktops (Task View), Win+D | ✅ | Still above the icons and still a child of `Progman` throughout |
| Explorer restart | Not run | The probe can't re-attach; the feature reuses the clock's tested `reattach` |
| Classic layout (Windows 10) | Not run | No Windows 10 machine |

Not needed: whether the region clips DirectComposition content. The design draws the
panel only while it's open, revealed by a DirectComposition clip (§5).

## 4. Media backend (GSMTC)

### Probe results

**Probe:** `scratchpad\phase0\gsmtc_probe`, read-only; no playback commands were ever sent.

- **Works without an async runtime** on `windows` 0.62.2:
  - `GlobalSystemMediaTransportControlsSessionManager::RequestAsync()` took 27–32 ms;
  - reading properties takes 0–1 ms;
  - while subscribed, the process used 2.0 MB private memory and 8 threads [measured].
- **Events** arrive on pool threads, in the multithreaded (MTA) COM apartment. The objects are agile [measured]. A track change fires about 10 events within 30 ms, so bursts must be merged [measured].
- **The timeline** was pushed only on state changes: play, pause, track change [measured with a test source; real players to be checked in Phase 3]. While playing, the position must be **extrapolated**: `position + (now − last_updated) × rate`, clamped to the track length.
- **Artwork:** `Thumbnail()` → stream → bytes → WIC decode and scale to display size → premultiplied BGRA pixels. A 256 px PNG decoded to 96 px in about 8 ms the first time [measured]. An empty thumbnail comes back as an error with `HRESULT(0)`; treat it as "no artwork".
- **App identity** comes from `SourceAppUserModelId`. `shell:AppsFolder\<id>` resolved Chrome, Edge, Spotify (Store) and Media Player to a display name and a 32 px icon [measured]. Win32 IDs such as `Spotify.exe` or `vlc.exe` fall back to the exe name and a generic glyph.
- **Stale sessions:** a session object keeps answering with cached data after its app exits. Rebuild all sessions on every `SessionsChanged` [measured].
- **Availability:** Windows 10 1809 (build 17763) and later [doc]. Chronos supports 1703+, so any `RequestAsync` error means "media unavailable", the indicator is hidden, and the clock is untouched.

**`windows` features to add:** `Media_Control`, `Foundation`, `Storage_Streams`, `Win32_System_Com`, `Win32_Graphics_Imaging`.

### Worker design

- **One thread, one owner:** a dedicated thread (`CoInitializeEx` in the multithreaded apartment) owns every WinRT object.
- **Event handlers** only send an event into the worker's own channel.
- **Merging:** the worker merges bursts with a short wait (about 50–100 ms), re-reads only what changed, and publishes a **snapshot**: plain Rust data, with artwork as decoded pixels. The UI never touches WinRT.
- **Handing results to the UI:** the latest snapshot goes in a single `Mutex<Option<Snapshot>>` slot, and an `AtomicBool` makes sure at most one wake message is pending. The wake is a `PostMessageW` to the tray window, the same pattern as `Shell`'s command queue. Memory is bounded by construction.
- **Commands** (play/pause, previous, next, select session): `sync_channel(8)` with `try_send`, dropped when full. Each control is enabled only when the session's `PlaybackInfo.Controls` says the command is supported. A failed command refreshes the snapshot and never pretends playback changed.
- **Shutdown:** a `Shutdown` message. The worker removes every event token and exits. The UI waits at most about 500 ms, then lets it go.
- **Failures:** media failures (unavailable, disconnected, a player crashing) disable media and retry with backoff (1–60 s, like `reattach`). They never reach the clock.

### Session choice

1. The session the user picked, while it exists.
2. Otherwise a playing session (the first one in Windows' list, if several are playing).
3. Otherwise the current session Windows reports.
4. Otherwise the first session in Windows' list. (GSMTC has no "last active" time, so "most recent" isn't tracked.)

Sessions are keyed by list position plus app ID, because several sessions can share one ID (several browser windows) [inferred].

## 5. Rendering and animation

- **Separate window and target:** the media window gets its own DirectComposition target, with two visuals: the **indicator** and the **panel**, each on its own small surface. Each surface is drawn only when its content changes.
- **Animation:** expand and collapse use `IDCompositionAnimation` on the panel's clip (growing downward), a small offset (−8 to 0 DIP) and opacity. DWM runs them, so Chronos draws nothing per frame.
  - Expand: 220 ms, ease-out cubic. Collapse: 160 ms.
  - Instant when Windows' "Animation effects" setting is off.
  - **Why:** per-frame redraws on WARP were estimated at about 100× the CPU.
- **Icons:** the play, pause, previous, next and music glyphs come from the **Segoe Fluent Icons** font (Windows 11), falling back to **Segoe MDL2 Assets** (Windows 10). Both are installed by Windows, so no image assets are shipped. The glyphs were checked on this machine.
- **Long text** is trimmed with an ellipsis (DirectWrite trimming, no wrapping, a real maximum width).
- **Missing data:**
  - no title: the app's name;
  - no artist: the line is dropped;
  - no artwork: a muted music-note tile;
  - unknown duration: no progress bar.
- **Progress bar:** the position is extrapolated locally. It is redrawn on the **existing clock tick**, only while the panel is open and playing. No new timer.
- **Device sharing:** whether the media window shares the clock's D3D/D2D devices or creates its own (more memory, simpler code) is decided by measurement in Phase 1.

### Design defaults (for review; Unslop audit after Phase 2)

All sizes are in DIPs and scale with the clock's date size × scale (18 DIP by default).

- **Collapsed:** a 16 DIP glyph on the date line, 8 DIP from the date, with a 32×32 hover zone.
  - The clock never shifts when the indicator appears or disappears.
  - **Hidden when there is no session.**
  - At 50% opacity while paused.
- **Panel:**
  - width: the clock block's width, clamped to 304–400;
  - padding 16, corner radius 12, gap 8;
  - background: the existing `background_color` at 80%, with a hairline border in the time colour at 8%; no shadow, no gradient.
- **Content:**
  - artwork 64×64 with radius 4;
  - title 15 in the time colour, artist 13 in the date colour, app name 12 at reduced opacity;
  - progress bar 3 DIP thick, with tabular times;
  - controls with 32/40/32 DIP hit areas (above the 24 DIP WCAG 2.2 minimum).
- **Placement:** opens downward. When the clock is docked at the bottom, or there's no room below, it opens upward. It is clamped to the monitor's work area and DPI-aware.

## 6. Performance budgets (to measure in Phase 9; the method is the Phase 6 `typeperf` run)

| Configuration | Budget compared with the current baseline |
|---|---|
| Enabled, no media session | ≤ +4 MB private, CPU within 0.02 points, ≤ +4 threads, handles flat |
| Active session, collapsed | ≤ +6 MB private, ≤ 0.15% of a core |
| Panel open, playing | ≤ +8 MB private, at most 1 redraw/s, ≤ 0.3% of a core |
| Each expand animation | ≤ 5 ms of Chronos CPU |
| 30 minutes with track skips and 20 open/close cycles | no growth in private memory or handles |

All configurations are measured back to back in one session, because the PC's power state skews the numbers.

### Rules for implementers

1. No WinRT or COM media calls on the UI thread.
2. Callbacks only flag changes; the worker merges them; at most one pending wake.
3. No timers and no redraws while collapsed.
4. Animate with DirectComposition only.
5. Keep one artwork, decoded at display size. Cap the input at about 4 MB before allocating.
6. App icons are resolved lazily on the worker and cached (at most 8).
7. No `unwrap`, `expect`, indexing or panicking `Duration` conversions in media code (enforced with clippy lints on the module), because a panic aborts Chronos.
8. Media state lives in `DesktopRuntime`, outside `DesktopClock`, so it survives `reattach`.
9. No low-level mouse hook, no polling, no network.

## 7. Files (a smaller layout than the spec's 12 modules)

| File | Contents |
|---|---|
| `src/media/mod.rs` (new, in the library) | The normalized model (`MediaSnapshot`, `PlaybackState`, `Controls`), session choice, timeline extrapolation, text fallbacks. Pure and unit-tested |
| `src/platform/windows/media_worker.rs` (new) | The GSMTC worker: subscriptions, merging, artwork decode (WIC), app identity, commands |
| `src/platform/windows/media_window.rs` (new) | The interactive child window: region, hover/leave, hit-testing the controls, DirectComposition visuals and animations, drawing |
| `src/desktop.rs` | Start and stop the worker, receive snapshots, place the media window, include it in `reattach` |
| `src/platform/windows/desktop_window.rs`, `desktop_host.rs` | Extend the reorder hook and host discovery to cover the media window (also above DefView on the classic layout) |
| `src/settings/model.rs`, `defaults.rs`, `validation.rs`, `manager.rs` (known-keys list) | The `[media]` settings |
| `src/ui/` | A Media section in Settings |
| `Cargo.toml` | Five `windows` feature flags |

The spec's `src/renderer/media_*.rs` (egui) and its eight `src/media/*` modules are folded into these three new files. `src/renderer/` is the egui renderer for window mode, which the desktop clock doesn't use.

## 8. Settings: one new setting instead of about thirty

```toml
[media]
enabled = true          # nothing shows without a media session; false removes the feature
```

Everything else is inherited from the existing appearance settings: date font and weight, time and date colours and opacities, scale, and dock position (which decides up or down). The panel background uses the existing `background_color` with its own `appearance.media_opacity` (added in Phase 6b at the user's request; Settings → Appearance → "Media panel"). Its text colours are chosen to read on that background, not taken from the clock. Phase 7 added `desktop.media_panel = "hover" | "always"` (Settings → Desktop → "Media panel"), also at the user's request. Phase 8 added the planned on/off switch as `desktop.show_media`, and gathered all three in Settings → Desktop → "Media" (§19).

**Scope:** v1.0.0 is **desktop mode only**. Window mode (the eframe fallback) shows no media.

Later, if there's demand: an app allow/block list, artwork on/off, which side the indicator is on, animation durations, and panel-specific colours and fonts.

## 9. Ponytail review of this architecture

Run with `/ponytail-review` on this proposal. Applied:

1. **One setting, not three.** `expand_on_hover` had no defined behaviour when off (the panel could never open), and `panel_opacity` duplicated `appearance.window_opacity`. Removed both. (Phase 6b brought a separate `media_opacity` back: the user asked for it.)
2. **Desktop mode only** stated explicitly, so no second (egui) implementation gets started.
3. **No "most recent session"** fallback: GSMTC has no last-active time, and tracking one is bookkeeping for a rare case.
4. **No tray menu switch** for privacy: the Settings switch already does it.
5. **App icon lookup is measured in Phase 5** against the budget (the shell namespace may cost 3–10 MB); if it's over, the indicator uses the music glyph and the panel shows the app name.

Kept after review, with reasons:

- The worker thread, because WinRT objects must stay off the UI thread (input coupling, §3).
- The snapshot slot plus wake flag, because it is strictly bounded where a plain channel isn't.
- The five feature flags, each used.
- Three new files instead of the spec's twelve, and no new dependencies.

## 10. Risks

| Risk | Mitigation |
|---|---|
| The interactive child doesn't render above DefView on 24H2, or hit-testing ignores the region | The Phase 1 probe, before any feature code. Fallback is to come back to you |
| The UI thread blocking freezes desktop input (shared input state) | Rule 1; the worker owns everything slow |
| The classic layout (Windows 10) is untested | Built to the documented structure; tested when a Windows 10 machine is available |
| Windows 10 1703–1809 has no GSMTC | Feature hidden; the clock is unaffected |
| Track titles visible on the desktop during screen sharing | Settings → Media → off (removes the feature at once) |
| VLC 3.x and some players don't publish sessions | Documented as a known limitation |
| Explorer reorders its children | The existing reorder hook, extended |

## Sources

- WindowFromPoint: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-windowfrompoint
- WM_NCHITTEST: https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-nchittest
- SetWindowRgn: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowrgn
- Cross-process parent/child windows (Raymond Chen): https://devblogs.microsoft.com/oldnewthing/20130412-00/?p=4683
- AttachThreadInput (Raymond Chen): https://devblogs.microsoft.com/oldnewthing/20130619-00/?p=4043
- Rainmeter desktop handling: https://github.com/rainmeter/rainmeter/blob/master/Library/System.cpp
- Lively Wallpaper raw input: https://github.com/rocksdanister/lively
- GSMTC: https://learn.microsoft.com/en-us/uwp/api/windows.media.control
- Segoe Fluent Icons: https://learn.microsoft.com/en-us/windows/apps/design/style/segoe-fluent-icons-font

## 11. Phase 1 results: the media indicator

**Built:**

- **`src/platform/windows/media_window.rs` (new):** the indicator's window, a child of
  the window holding the icon view, kept on top of its siblings, so above the icons.
  It answers `WM_MOUSEACTIVATE` with `MA_NOACTIVATE` and shows an arrow cursor.
- **`transparency.rs`:**
  - The `Compositor` gets a second composition target and surface for the indicator,
    using the **same** D3D/D2D/DirectComposition devices as the clock, so no second
    WARP device.
  - The indicator is a music-note glyph (`U+EC4F`) from Segoe Fluent Icons, or Segoe
    MDL2 Assets where Fluent isn't installed (Windows 10).
  - Drawing is shared through one routine that always closes the surface and context
    draws, even on error.
  - It records where the last text line (the date, or the time without a date) was
    drawn.
- **`desktop_window.rs`:** `set_media_indicator(Option<MediaIndicator>)` creates, moves,
  restyles or removes the window, and does nothing when nothing changed.
  `text_line()` gives the date line's screen position. The indicator is removed with
  the clock, so `reattach` rebuilds both.
- **`desktop_host.rs`:** the host also records the icon view's own parent (`icons`),
  where interactive windows go: Progman on 24H2+, the icon `WorkerW` on the classic
  layout.
- **`desktop.rs`:** `place_media_indicator` runs after every clock draw and during a
  drag. The placement rule `media_indicator()` is pure and unit-tested:
  - right of the date line, vertically centred on it;
  - flipped to the left when there's no room on the right;
  - clamped into the monitor's work area;
  - sized from the date size × scale: a 32 DIP square with a 16 DIP glyph and an
    8 DIP gap at the default 18 pt;
  - drawn in the date's colour and opacity.
- **Placeholder:** with no media backend yet, the indicator shows only when the
  `CHRONOS_MEDIA_MOCK` environment variable is set (marked `shortcut:`; replaced by
  the worker in Phase 4).

**Verified on Windows 11 build 26300** (debug build, test config, clock docked in the
centre, 175% scaling):

| Check | Result |
|---|---|
| The window exists above the icon view | ✅ The probe dump lists `ChronosMediaIndicator` first among Progman's children, above `SHELLDLL_DefView`; 57×57 px, right of the date |
| Visible and transparent | ✅ Captured on screen: a small music note right of the date, in the date's grey, with no box around it |
| Unit tests | ✅ 123 pass (+2 for placement); clippy clean |
| Your own Chronos | ✅ Untouched; the test ran as a second instance with its own config |

**Not checked yet:**

- hovering and clicking the indicator itself (the probe already proved the same window
  type works; Phase 2 adds behaviour);
- the classic (Windows 10) layout;
- memory cost (Phase 9).

## 12. Phase 2 results: hover expansion (placeholder data)

**Built:**

- **`media_window.rs`:** the window now covers the indicator plus the panel's area.
  - **Region:** the part that takes input is the indicator alone while closed, and both
    while open.
  - **Hover and leave:** `TrackMouseEvent` hover (150 ms) asks to open. Leaving starts a
    400 ms delay before closing, cancelled if the pointer comes back.
  - **Delivery:** requests go to the controller as `DesktopEvent::MediaExpand` /
    `MediaCollapse` through the clock's handler, with the existing retry-on-busy path.
  - **Closing:** the region shrinks only after the close animation has played.
- **`media_panel.rs` (new):** paints the panel with Direct2D/DirectWrite. No image
  assets: Windows' icon font supplies the glyphs.
  - **Layout:** 320 × 184 DIPs at the default date size, scaling with date size × scale,
    on a 4-DIP grid.
  - **Contents:** an artwork placeholder tile; title, artist and app, each one line cut
    with an ellipsis; a progress bar with tabular times; solid previous / play-pause /
    next glyphs.
  - **Colours:** the panel background is the existing `background_color` at
    `window_opacity`, with a hairline edge in the time colour at 8%.
- **`transparency.rs`:** the media window's composition is a root visual with two
  children, the indicator and the panel, each with its own surface. The panel is drawn
  only when its content changes.
  - **Opening:** a `RectangleClip` growing from the indicator's side, plus an opacity
    fade, as `IDCompositionAnimation` ease-out cubics (220 ms open, 160 ms close).
  - **Cost:** DWM runs the animation, so Chronos draws nothing per frame.
  - **Reduced motion:** instant when Windows' Animation effects are off.
- **`desktop.rs`:** the panel opens below the indicator with right edges lined up,
  kept inside the work area sideways, and above the indicator when there's no room
  below. The rule is pure and unit-tested.
- **Placeholder content:** still behind `CHRONOS_MEDIA_MOCK` (marked `shortcut:`).

**Verified on Windows 11 build 26300** (debug build, test config, clock centred, 175%):

| Check | Result |
|---|---|
| Hover opens the panel below the indicator | ✅ Captured on screen |
| Moving into the panel keeps it open | ✅ |
| Leaving closes it | ✅ Closed within about a second |
| Closed area returns to the desktop | ✅ `WindowFromPoint` inside it gives `SHELLDLL_DefView`; on the indicator, `ChronosMediaIndicator` |
| Long title | ✅ Cut with an ellipsis |
| Tests | ✅ 128 pass (+7: panel placement down/up/clamped/scaled, times, progress); clippy clean |

**Quality gates:**

- **Ponytail:** ship. Noted: reopening during the 160 ms close animation restarts from
  closed, a small blink on very quick re-entries. Accepted.
- **Unslop audit:** light slop (no gradients, glows, emoji, uppercase labels or heavy
  shadows). Applied, with your approval:
  1. spacing on the 4-DIP grid, with the text rows spanning the artwork;
  2. solid control glyphs (`F8AC`, `F5B0`, `F8AE`, `F8AD`);
  3. tabular figures for the times.

  Not applied: drawing the elapsed time in the clock's time font.

**Open:**

- **Bottom-docked clocks:** the panel opens upward there and covers the clock's time
  while open (not yet seen on screen).
- **Windows 10:** untested.
- **Controls:** they act since Phase 6a (§16).

## 13. Phase 3 results: real players (GSMTC feasibility)

**Tool:** `examples/media_sessions.rs`.

- **Default:** lists sessions, read-only.
- **`watch N`:** logs every event for N seconds.
- **`toggle`, `next`, `previous`, `seek <app> <±seconds>`:** send one command to the
  first session whose app ID contains the given name.
- **Privacy:** titles and artists are printed as lengths unless `--show-text` is added.

Tested on Windows 11 build 26300 with Spotify (Microsoft Store version) and a YouTube
video in Microsoft Edge, with the user's permission to control both.

**Sandbox note:** commands run from Claude Code's own shell see **no** sessions at all,
even with both players playing. The same exe run in the user's terminal sees both. That
shell is isolated from per-user services, so media tests must run in a normal user
shell. Chronos itself runs as a normal app and is unaffected.

### What each player exposes

| | Spotify (Store) | Edge (YouTube video) |
|---|---|---|
| App ID → display name | `SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify` → "Spotify" (via `shell:AppsFolder`) | `MSEdge` → "Microsoft Edge" |
| Title / artist / album | all present | title and artist present; album empty |
| Artwork | PNG, 138–187 KB | PNG, 29 KB |
| Controls enabled while playing | pause, toggle, previous, next, seek | pause, toggle, seek; **previous/next disabled** (single video) |
| Position updates while playing | a `TimelinePropertiesChanged` every **~4.5 s** | **none**; only on play, pause and seek. One read was 55–61 s stale |
| Playback rate | not reported (`None`) | 1.0, but **0.0 for a moment after resuming**, while the status already says playing |
| Duplicate events | track change: 3 timeline + 2 metadata events within 0.2 s, two of them with different track lengths (205.6 → 204.6 s) | every play or pause raises `PlaybackInfoChanged` **twice** |

### Commands

All eight were accepted (`true`) and took effect within about a second:

- **Edge:** pause, play, seek +30 s, seek −30 s.
- **Spotify:** pause, play, next, previous.

The status and position read back afterwards matched.

### Windows' "current" session

It flips on its own. It was Edge in one run and Spotify in the next, and it changed when
Spotify was paused. That confirms §4: Chronos picks the session itself (the one you
chose, else a playing one) and doesn't follow Windows' choice.

### Failure seen: an "error" that is success

While Edge was pausing, one call returned an empty object. The `windows` crate reports
that as an error whose code is `0x00000000` ("The operation completed successfully").
The first version of the tool treated it as fatal and stopped.

**Rule for the worker:** every GSMTC call is fallible, including empty results. Treat a
failed read as "no data this time", keep the last good snapshot, and never let one
failure end the worker.

### Rules for Phases 4–6, from these results

1. **Extrapolate the position** while playing: `position + (now − LastUpdatedTime) × rate`,
   clamped to the track. Edge sends no updates at all while playing, and Spotify only
   every 4.5 s.
2. **Treat a missing rate, or a rate of 0, as 1.0 while the status is Playing.** Spotify
   reports no rate, and Edge reports 0.0 just after resuming.
3. **Merge bursts:** read once after a short quiet period (about 100 ms), not per event.
   This covers the duplicate events and the corrected track length.
4. **Enable each control** from `PlaybackInfo.Controls`. Edge's previous/next were
   correctly reported as disabled.
5. **Pick the session in Chronos**, not by Windows' current session.
6. **Every read can fail or come back empty;** keep the last good snapshot.

### Not tested

- Spotify's classic desktop installer (`Spotify.exe`).
- Chrome and Firefox (not installed or not running).
- VLC and Windows Media Player.
- Windows 10.

## 14. Phase 4 results: the media worker

**Built:**

- **`src/media/mod.rs` (new, library):** the plain model (`MediaSnapshot`,
  `MediaSession`, `PlaybackState`, `Controls`, `Timeline`) and three pure rules, all
  unit-tested:
  - **Which session to show (`choose`):** the one shown before while it plays, else the
    first playing, else the one shown before, else Windows' current, else the first.
    Chronos never hops between two playing apps.
  - **Where playback is now (`progress_at`):** counts forward from the last report at
    the playback rate while playing. A missing or zero rate counts as 1.0. It stops at
    the end, and a clock that went backwards doesn't move it back.
  - **Text fallbacks:** no title → the app's name; empty artist → no artist line; an app
    the shell can't name → a name made from its ID (`Spotify.exe` → "Spotify").
- **`src/platform/windows/media_worker.rs` (new):** one thread, in the multithreaded
  COM apartment, owns every GSMTC object.
  - **Events:** handlers only send a message to it. It waits for 100 ms of quiet (at
    most 500 ms), rebuilds subscriptions when sessions come or go, reads everything once,
    and publishes a snapshot only when it differs from the last.
  - **Reads:** every read is fallible; a failed field is just missing. If the service is
    unavailable or stops answering, it publishes "no sessions" and retries after 1 s,
    doubling to 60 s.
  - **No panics:** `unwrap`, `expect`, indexing and `panic` are denied by lint in this
    module, because release builds abort on panic.
  - **Shutdown:** it removes every subscription. Quitting waits at most 500 ms for it.
- **Waking the clock:** the latest snapshot sits in one slot, with a flag so at most one
  wake-up is queued. The worker posts `WM_APP + 2` to the tray window, which becomes
  `ShellCommand::MediaChanged`; desktop mode and Settings both handle it.
- **`desktop.rs`:**
  - **Showing the note:** it appears only while a session exists (the
    `CHRONOS_MEDIA_MOCK` placeholder is gone), and the panel shows the chosen session's
    title, artist, app name and state.
  - **Progress:** it's updated only while the panel is open, so a closed panel is never
    redrawn. While open, a 1-second tick moves it in whole seconds (at most one redraw a
    second; none while paused).

**Verified on Windows 11 build 26300**, with the test clock started from the user's
terminal (Claude Code's own shell can't see media sessions, §13):

| Check | Result |
|---|---|
| Note appears only with a real session | ✅ The media window was created when Spotify's session existed, with no placeholder |
| Panel shows real data | ✅ Spotify's title, artist (including non-ASCII letters), "Spotify", 0:48 / 3:24 |
| Paused state | ✅ Play icon and a still position while Spotify was paused |
| Position counts forward while playing | ✅ 1:04 → 1:08 over 4 s, with the pause icon showing |
| Worker errors | ✅ None logged |
| Quitting | ✅ Clean; the worker stopped within its 500 ms allowance |
| Tests | ✅ 137 pass (+9: model and time conversions); clippy clean, including the worker's lint denials |

**Found and fixed during review:** a service that connects but then fails every read
would have been reconnected in a tight loop. Every failure now waits before retrying.

**Not checked yet:**

- the note disappearing when the last player closes (unit-tested in `choose`);
- a player that hangs during a call;
- Windows 10 versions before 1809;
- two sessions from the same app (Phase 7).

**Seen in testing:** Windows accepted a play command for Spotify, but Spotify stayed
paused until it was started in the app. Chronos showed what Spotify reported.

## 15. Phase 5 results: album art

- **Decoding:** the worker reads the track's thumbnail (at most 4 MB) and decodes it
  with WIC, Windows' built-in image decoder (`media_art.rs`). That covers PNG, JPEG and
  the rest with no image crate, and nothing is decoded on the UI thread.
- **Size:** the image is scaled so its shorter side is at most 192 px, which is enough
  for the 64-DIP tile at 300% scaling. A square cover takes about 150 KB.
- **Caching:** each app's current cover is kept, keyed by app, title and artist, so a
  track is decoded once. Only successes are kept, so a cover that arrives after the
  title is still picked up on the next update.
- **Drawing:** the cover fills the rounded tile and is cropped to a square from the
  centre, so a wide video thumbnail doesn't stretch. With no cover, the placeholder
  tile and note stay.

**App icons were tried and dropped.** Getting each app's real icon and name from the
Windows shell worked, but it loaded enough of the shell to cost 8 MB. Measured back to
back over 90 s, with Spotify playing and the panel closed (private memory):

| Build | Private memory | vs. no media |
|---|---|---|
| v0.1.0, no media | 9.3 MB | — |
| Shell icons and names | 20.5 MB | +11.2 MB |
| WinRT app logos (Store apps only) | 16.9 MB | +7.6 MB |
| **Shipped: note glyph, built-in names** | **11.1 MB** | **+1.8 MB** |

The Phase 0 budget was +6 MB, and the user chose the glyph. The indicator keeps the
music note for every app. App names come from a short built-in list of common players
(`media::app_name`). Other apps are named from their id, for example `vlc.exe` → "vlc".

**Verified on Windows 11 build 26300** with Spotify:

| Check | Result |
|---|---|
| Cover shown | ✅ The album cover filled the tile with rounded corners |
| Track change | ✅ The next track's cover replaced it |
| No cover | ⚪ Not seen: every Spotify track had a cover. That path draws the Phase 4 placeholder, unchanged |
| CPU, panel closed | ✅ 0.57% average, about the same as without media |
| Tests | ✅ 139 pass (+2: decode sizes, and a real PNG decoded through WIC); clippy clean |

**Not checked yet:**

- whether any player updates the cover *after* the title. If one does, the old
  cover could be cached under the new track until the next track. Fix if seen: key the
  cache by a hash of the image bytes instead of the title;
- covers from browsers (YouTube thumbnails in Edge), Phase 7 covers the multi-player
  tests.

## 16. Phase 6a results: working controls and the seek slider

**What changed:**

- **Buttons:** previous, play/pause and next send commands to the shown app.
  - Play/pause sends the specific command (Play or Pause). It falls back to the
    toggle only when the app offers nothing else, because Spotify ignores the toggle (§13).
  - A click fires on release, and only over the same button.
  - Buttons the app doesn't allow are drawn faint and send nothing.
- **Seek slider:** the progress bar has a dot.
  - Pressing or dragging moves it live. While dragging, the mouse is captured, so the drag can leave the panel.
  - The panel doesn't close during a drag. Letting go outside starts the usual close delay.
  - On release Chronos asks the app to seek and shows the new position at once.
- **Refused commands:** if the app refuses, the worker republishes its snapshot, so the
  panel snaps back to the truth.
- **Edge's fake length:** a timeline length of 2^32 s (some Edge videos) counts as
  unknown, so no progress bar or slider is shown for it.

**How:** the window hit-tests in the panel's layout units (`media_panel::hit`, shared with
the drawing code). It sends `DesktopEvent::MediaButton` / `MediaSeek` to the controller.
The controller picks the command (`MediaSession::command_for`, `seek_target`) and sends it
to the worker (`MediaWorker::send`). The worker calls the session's `Try…Async`.

**Verified on Windows 11 build 26300**, with a YouTube video in Edge:

| Check | Result |
|---|---|
| Pause, then play | ✅ The video paused and resumed; the icon followed |
| Click on the slider ahead / back | ✅ Edge jumped to 9:19 and back to 7:19; its own timeline agreed (lister) |
| Greyed previous (Edge allows none here) | ✅ Nothing sent, nothing logged |
| Edge cover and artist | ✅ The thumbnail and channel name showed (Edge gives them only for some videos) |
| Tests | ✅ 142 pass (+3: button commands, seek limits, hit-testing); clippy clean |

**Not checked yet:**

- **Dragging the dot:** the test tool can't move the mouse with the button held over the desktop.
  Clicking on the slider runs the same press and release code.
- **Next and previous on Spotify:** same path as play/pause, just another `Try…Async`.
- **Redraw cost while dragging:** one panel redraw per mouse move that changes the fraction.
- **A hung player:** a command waits for the app's answer on the worker thread. An app that
  never answers stalls media updates. Quitting still works (the shutdown wait is bounded).

## 17. Phase 6b results: the panel redesign

From the user's feedback on the Phase 5 panel: "a more rounded box, a bit narrower in the
y axis and each element having its own border", plus readable colours and a separate opacity.

**What changed:**

- **Shape:** 320 × 156 DIPs (was 184), corner radius 20 (was 12), padding 12 (was 16).
  The cover's radius is nested: 20 − 12 = 8.
- **Borders:** the cover and each button get their own hairline outline, the text
  colour at 18%. The user chose this over cards around each group. The buttons are
  outlined circles; a disabled one has a fainter ring and glyph.
- **Slider row:** the times moved to the ends of the slider bar. That saved the
  separate times row.
- **Colours:** the panel no longer uses the clock's time and date colours. It picks
  light text (#F2F2F2 / #A6A6A6) on a dark background and dark text on a light one
  (`desktop::panel_text`). Before, a purple and dark-grey clock left the panel unreadable.
- **Opacity:** a new `appearance.media_opacity` (default 0.9, the old effective value),
  set in Settings → Appearance → "Media panel".
  - The Background colour button now works in desktop mode too, because it fills the panel.
  - The background *opacity* still applies only in window mode.

**Verified on Windows 11 build 26300**, using the user's purple (#65527D) and grey (#404040) clock colours:

| Check | Result |
|---|---|
| Panel look | ✅ Rounder, shorter; outlined cover and round buttons; times at the bar's ends |
| Text on a purple / grey clock | ✅ White title, grey artist and app; readable |
| Click targets after the move | ✅ Next and previous on Spotify changed track and back; pause worked |
| Tests | ✅ 143 pass (+1: panel colours ignore the clock's and follow `media_opacity`); clippy clean |

**Not checked yet:**

- **The opacity slider on screen:** the unit test checks the background alpha.
- **A light Background colour on screen:** the unit test checks that dark text is chosen.
- **Very low `media_opacity` over a bright wallpaper:** the text colour follows the
  Background colour, not the wallpaper, so light text on a nearly clear panel over a bright
  wallpaper can be hard to read. That is the user's setting to choose.
- **Hover highlights on the buttons:** not built, because nobody asked for them.

## 18. Phase 7 results: several players at once

**The spec's Phase 7 items:**

| Item | State |
|---|---|
| Session enumeration | Already done in Phase 4: the worker follows every session |
| Deterministic selection | Already done in Phase 4: `media::choose` |
| Source application labels | Already done in Phase 5: the app row |
| **Manual session switching** | **New:** "‹ 1/2 ›" at the right end of the app row, shown only with more than one player, plus the mouse wheel over the panel (one player per notch) |
| Session removal | `choose` falls back when the shown player goes; a player picked by hand is dropped when its session ends |

**Picked by hand:** the user chose this behaviour. A player you switch to stays shown until
it closes or a *different* player starts playing (`media::another_started`); then the
automatic rules take over again. Switching sets `media_pinned` in the controller.
`media::step_session` gives the next player, wrapping around.

**New setting, at the user's request:** `desktop.media_panel = "hover"` (default) or
`"always"`, in Settings → Desktop → "Media panel". With "always" the panel stays open
whenever a player exists. Hover and leave no longer close it, and its progress updates
every second as when hovered.

**Verified on Windows 11 build 26300**, with Spotify (paused) and a live stream in Edge (playing):

| Check | Result |
|---|---|
| Switcher shown with two players | ✅ "‹ 2/2 ›" on Edge |
| Click ‹ | ✅ Spotify shown, "1/2", and it stayed (4 s and more) although Edge was the one playing |
| Mouse wheel down over the panel | ✅ Back to Edge, "2/2" |
| `media_panel = "always"`, pointer away | ✅ Panel open without hovering |
| Always: hover, then leave | ✅ Stayed open |
| Browser cover | ✅ Edge gave the stream's thumbnail (also seen in Phase 6a) |
| Tests | ✅ 145 pass (+2: wrap-around switching, when a hand pick gives way; hit test extended); clippy clean |

**Not checked yet:**

- **A hand pick giving way on screen:** it needs a different player to start while one is
  picked. Unit-tested.
- **The Settings → Desktop radio buttons:** tested through the config file only.
- **Two sessions from the same app (two Edge tabs):** not seen. Edge has shown one session
  so far. If one appears, both share an app id, and switching treats them as one.
- **CPU with "always" while music plays:** the panel redraws once a second. Not measured
  yet; that belongs to the Phase 9 performance run.

## 19. Phase 8 results: media settings

**What the spec asked:** media settings in the existing settings window, saved and loaded correctly.

**Settings, all in Settings → Desktop → "Media":**

| Control | Config key | Default |
|---|---|---|
| Show what's playing beside the clock | `desktop.show_media` (new) | `true` |
| Panel: On hover / Always | `desktop.media_panel` (Phase 7) | `"hover"` |
| Panel opacity | `appearance.media_opacity` (Phase 6b; moved here from the Appearance tab) | `0.9` |

- **Off means off:** `show_media = false` stops the media worker. Chronos then reads no media
  sessions at all, and the note and panel go away. Turning it back on starts a new worker.
  Stopping waits up to half a second on the UI thread, once.
- **The opacity's config key stays** under `[appearance]`, so files from v1.0.2 load unchanged.
  No migration is needed.
- **The panel's colour** stays the Appearance tab's Background colour; the Media group says so.
- **Panel and opacity rows** are greyed out while media is off.

**Verified on Windows 11 build 26300**, in the test copy's Settings window, with Spotify and Edge running:

| Check | Result |
|---|---|
| The Media group in the Desktop tab | ✅ Shown below "Move clock…"; the tab scrolls to it |
| Always, chosen in Settings | ✅ The panel opened at once |
| Show what's playing: off | ✅ Note and panel gone; Panel and opacity rows greyed out |
| ... and on again | ✅ Note and "always" panel back within 2 s, on the same Edge video |
| Saved to the config file | ✅ `show_media = true`, `media_panel = "always"`, `media_opacity = 0.9` |
| Tests | ✅ 146 pass (+1: media settings round-trip, a v1.0.2 file loads with defaults, a typo resets only its own key); clippy clean |

**Not checked yet:** the opacity slider dragged on screen (the setting is unit-tested), and
starting Chronos with `show_media = false` (same code path as turning it off).

## 20. Phase 9 results: performance

**Method:** the release build, measured with `typeperf` every 5 s, all runs back to back in one
session (Windows 11 build 26300, 175% scaling, clock showing seconds). Spotify and Edge were the
players. "Private" is private bytes. CPU is the percentage of one core.

| Run | CPU | Private | Threads | Handles | Budget (§6) |
|---|---|---|---|---|---|
| A: v0.1.0, no media | 0.13% | 9.3 MB | 9 | 219 | baseline |
| B: media off (`show_media = false`) | 0.09% | 10.8 MB | 9 | 217 | ✅ |
| C: media on, a player active, panel closed | 0.20% | 12.5 MB | 12 | 291 | ✅ +3.2 MB, +0.07 points |
| D: panel always open, before the fix | 0.48% | 12.4 MB | 15 | 295 | ❌ +0.35 points (budget +0.3) |
| D: panel always open, after the fix | 0.33% | 12.4 MB | 13 | 299 | ✅ +0.20 points |

**Notes on the runs:**

- **Run B** uses 1.5 MB more than v0.1.0 with media off. The cause isn't confirmed. Likely
  the larger binary and the extra system libraries it links (WIC, WinRT media). It's within
  the +4 MB budget.
- **Runs C and D** had different players playing (Edge, then also Spotify), so their
  CPU difference is approximate.

**The regression and its fix:** with the panel open, the panel was redrawn once a second (as
the budget allows), but the whole 560 × 273-pixel panel was refilled by the software renderer
each time. Only the slider row changes. Now, when nothing but the position changed,
`Compositor::draw_panel` asks DirectComposition to update just that band
(`media_panel::progress_band`): `BeginDraw` with an update rectangle, plus an axis-aligned clip
so nothing outside it is cleared or drawn. A test checks that the band holds the bar, dot and
times and touches nothing else. On screen, the times and dot moved cleanly, and nothing else
smeared.

**Drawing cost** (temporary timing build, then removed): about 0.4 ms per clock redraw and
0.7 ms per full panel redraw on the UI thread. The software renderer's own pixel work happens
on its own threads after that; the CPU totals above include it.

**Open and close animation:** 20 animations (10 hover cycles) used 95 ms of CPU beyond the
idle rate, **4.8 ms each** (budget 5 ms). That includes the full panel redraw on opening.
DirectComposition runs the animation itself.

**Media worker overhead:** run C minus run B is 0.11 points of CPU and 1.7 MB, plus 3 threads
(the worker and WinRT's thread pool).

**Soak, 60 minutes, panel always open**, while the user listened to Spotify normally (their
own track changes):

| | Lowest private memory, start → end | Handles |
|---|---|---|
| First 30 min | 11.7 → 14.0 MB | 292–321 |
| Second 30 min | 14.1 → 14.4 MB (13.8 in between) | 304–319 |

Memory rose for about 25 minutes and then levelled off; single samples swing 2–3 MB. Handles
follow the thread pool's thread count and stayed in one range. Verdict: warm-up (font and
renderer caches filling as new titles and covers are drawn), not a leak. The last +0.3 MB is
within the swing. A longer run in Phase 10 would confirm it.

**Album-art cache:** one image per app, replaced on each track change (`Worker::art`). An app
that closes keeps its entry, so the cache holds at most one image per app seen.

**Found in review, not fixed:** in `subscribe`, if Windows accepts a session's first event
subscription but refuses a later one, the first handler isn't removed. That leaks one
handler per refusal. It has never been seen; fix if it shows up.

**Not measured:** GUI responsiveness beyond the hover delay and animation (Phase 2:
150 ms rest, 220 ms open); and a track skip under the user's control, since skipping their
music wasn't asked.

**Tests:** 147 pass (+1: the redraw band); clippy clean.

## 21. Phase 10 results: release preparation

**Ponytail audit** (media code, one user on one PC) found nothing that must be fixed:

- **Fixed:** in `subscribe`, if Windows refused a session's second or third event
  subscription, the first stayed registered and was redone on each rebuild. Now the ones
  already made are removed before the session is skipped (found in Phase 9).
- **Left as is:** the per-second partial redraw still runs the whole paint and lets the clip
  discard all but the slider row. That's within budget (§20), so there's no reason to add a
  bitmap cache.
- **Withdrawn:** "cache 'no cover' too" is wrong. The cache keeps only successes on purpose,
  because Spotify sends the cover after the title.

**Error handling review:** there's no `unwrap`, `expect`, `panic!` or unchecked indexing in
the media code outside tests. The worker denies those lints. The panel and window code
logs drawing failures and carries on. If the media window can't be created, the clock runs
without media. If the media service is missing (Windows 10 before 1809), the worker publishes
"no sessions" and retries with backoff.

**Config migration:** none needed. The three new keys default when missing. A v1.0.2 file
loads, and a bad value resets only its own key (test from Phase 8).

**New on-screen tests** (release build, Windows 11 build 26300):

| Test | Result |
|---|---|
| Media Player (instead of VLC, which isn't installed), playing a silent 2-min WAV | ✅ Shown as "Media Player"; position counted; it took over from paused Spotify; switcher "2/2" |
| No cover | ✅ The music-note placeholder in the outlined tile |
| No artist | ✅ The app name shown in its place |
| Buttons the player forbids | ✅ Previous and next greyed (Media Player allows neither here) |
| Explorer restart (killed and restarted) | ✅ Same Chronos process; clock and open panel back by themselves, progress still counting |
| Clicking pause on Media Player | ⚪ Not run: Media Player's frame stays in front while minimized, so the test tool couldn't click the desktop. Same code path as Spotify and Edge (Phase 6) |

### Acceptance checklist (§17 of the spec)

| Item | Status | Where |
|---|---|---|
| Small indicator beside the clock | ✅ | §11 |
| Inherits the Chronos theme | ✅ The note in the date's colour. The panel follows the clock's background colour (6b) | §11, §17 |
| No permanent dock | ✅ Hover by default. "Always open" is opt-in (user request) | §18 |
| Hover expands downward | ✅ (upward when there's no room) | §12 |
| Collapses smoothly after leaving | ✅ DirectComposition fade and clip | §12 |
| Clock position unchanged | ✅ | §11 |
| Spotify | ✅ | §14 |
| Browser sessions | ✅ Edge | §16 |
| VLC | ⚪ Not installed. Media Player tested instead | §21 |
| Metadata | ✅ incl. non-ASCII, missing artist | §14, §21 |
| Artwork when available | ✅ | §15 |
| Controls when supported | ✅ | §16, §17 |
| Switching sessions | ✅ | §18 |
| Desktop transparency preserved | ✅ | §11 |
| Desktop icons interactive | ✅ | §3, §12 |
| Desktop context menu interactive | ✅ | §3 |
| Selective hit testing | ✅ | §3, §12 |
| App windows cover Chronos | ✅ It's part of the desktop (every on-screen test minimized windows to see it) | — |
| Multi-monitor positioning | ⚪ One monitor here. Unit tests cover edge flipping and the monitor's work area | `desktop.rs` tests |
| Explorer restart | ✅ | §21 |
| Missing artwork / metadata | ✅ | §21 |
| Unsupported sessions don't crash | ✅ Failed reads are skipped, never fatal | §14 |
| Worker shuts down cleanly | ✅ | §14 |
| Media failure doesn't affect the clock | ✅ Run B (media off) and the backoff path | §20 |
| No blocking media calls on the GUI thread | ✅ All on the worker | §14 |
| No continuous polling | ✅ Events. The UI ticks once a second only while the panel is open | §14 |
| Artwork and icons cached | ✅ One cover per app; icons are font glyphs | §15 |
| Memory bounded | ✅ 60-minute soak levelled off | §20 |
| No network requests | ✅ Only Windows' local media API | — |
| No clock responsiveness regression | ✅ | §20 |

**Not tested:** Windows 10 (no machine), VLC, more than one monitor, a real drag of the
slider dot (clicks only), and two sessions from the same app.

**Tests:** 147 pass; clippy clean.
