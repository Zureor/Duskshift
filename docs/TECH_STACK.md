# DuskShift — Tech Stack and Architecture

Status: draft for approval · 2026-12-19

## 1. Approaches considered

All approaches share the same base:
- A Rust tray process built on plain Win32.
- A settings panel that runs as a **separate process of the same exe**, so closing it frees its memory completely.
- Offline sun times, TOML settings, and a single exe.

The difference is the tray menu.

| # | Approach | Trade-off | Verdict |
|---|---|---|---|
| 1 | **Owner-drawn Win32 menu** (`windows-rs`) | Exact Win11/Fluent look: tall rows, icon glyphs, theme colours. Costs about 300–400 more lines of GDI drawing code and testing at each display scale. | **Chosen** by owner. |
| 2 | Stock menus via the `tray-icon` + `muda` crates | Very little code, but compact rows you can't control, patchy dark menus, and a stock look. | Rejected: not polished enough. |
| 3 | A Slint popup as the menu | Keeps Slint loaded in the tray process all the time (+20 MB). | Rejected: breaks the RAM goal. |
| 4 | WinUI 3 for the panel | The most authentic Fluent look, but needs the Windows App SDK runtime and is painful to use from Rust. | Rejected. |
| 5 | Classic Win32 dialog for settings (same process) | Tiny, but looks like Windows 7/10. | Rejected: not polished enough. |

## 2. Stack

| Concern | Choice | Notes |
|---|---|---|
| Language | Rust, stable, edition 2024 | |
| Win32 / WinRT bindings | `windows` crate (windows-rs) | Only the features actually used, to keep builds small. |
| Settings UI | `slint` with `backend-winit` and `renderer-software`, **fluent** style | The software renderer avoids loading GPU driver DLLs. The style is set in `build.rs` through `slint-build`. |
| Settings file | `serde` + `toml` | |
| Sun times | `sunrise` crate, **pinned to an exact version** | Pure computation, no network. Returns UTC timestamps. Polar-day/night output differs between versions, so check the pinned version with a test. If it can't report "no sunrise/sunset", write the NOAA algorithm by hand in `schedule.rs` (about 60 lines). |
| Local time / DST | `chrono` (`default-features = false`, features `clock`, `std`) | Converts UTC sun times and "HH:MM" to local instants. Uses Windows timezone data. |
| Resources | `embed-resource` in `build.rs` | Embeds the `.ico` files, the version info, and the app manifest. |
| App manifest | PerMonitorV2 DPI awareness, Common Controls v6, `supportedOS` Win10/11 | |

No other dependencies without a reason written in this file.

### Release profile
```toml
[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```
The exe is built with `windows_subsystem = "windows"`, so no console window appears.

## 3. Process model

```
duskshift.exe            → tray process (always running, ≤ 3 MB)
duskshift.exe --settings → settings panel process (spawned on demand, exits on close)
```

- **Single instance:** the tray creates the named mutex `Local\DuskShift.Tray`. A second plain launch finds the existing tray window with `FindWindowW("DuskShiftTray")`, posts `WM_APP_SHOW_MENU` to it, and exits.
- **Only one panel:** the panel creates the mutex `Local\DuskShift.Settings`. If the mutex already exists, the new panel brings the existing panel window to the front and exits.
- **The tray window** is a hidden **top-level** window (`WS_POPUP`, never shown). It must not be a message-only window (`HWND_MESSAGE`): those don't receive the broadcasts DuskShift relies on (`WM_SETTINGCHANGE`, `TaskbarCreated`, `WM_TIMECHANGE`).
- **Panel → tray communication:** the panel writes `settings.toml` (to a temp file, then renames it over the original, so the write is atomic). Then it posts `WM_APP_RELOAD` to the tray window. The tray re-reads the file and reschedules.
- **Tray → panel state:** the panel calls `SendMessageTimeoutW(tray, WM_APP_GET_STATE)`. The tray returns a packed `LRESULT`:
  - bit 0: dark
  - bit 1: override active
  - bit 2: hotkey registration failed
  - bits 8–23: next switch, in minutes since local midnight (0xFFFF = none)

  The panel asks for this when it opens, and after every reload or toggle it sends. No other channel is needed.
- **Foreground:** the tray calls `AllowSetForegroundWindow(child pid)` after spawning the panel, so the panel can take focus even when it opened without a click (first run).
- **"Detect location"** runs in the panel process (WinRT `Geolocator`), so the tray process never loads WinRT.

### Footprint rules for the tray process
- It never touches Slint code paths or WinRT.
- It has no threads besides the main message loop.
- It doesn't poll. It wakes only on:
  - `SetTimer` for the next switch
  - `WM_POWERBROADCAST` (resume)
  - `WM_TIMECHANGE`
  - `WM_SETTINGCHANGE` (`ImmersiveColorSet`)
  - `WM_HOTKEY`
  - tray callbacks
  - `WM_APP_*`
- After each switch, and after the menu closes, it calls `SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX)` to trim the working set.
- **Metric:** Task Manager ▸ Details ▸ "Memory (active private working set)". The target is ≤ 3 MB idle.
- **Risk:** the statically linked Slint and winit code may add DLL imports that load at startup even in tray mode. Measure this in milestone 1. If it breaks the budget, split the panel into a second exe (`duskshift-settings.exe`), keeping the same panel code. The single-exe promise then becomes "one zip with two exes".

## 4. Module layout

Keep the file count low. One file per real responsibility:

```
Cargo.toml
build.rs                 slint-build (fluent style) + embed-resource
res/                     icons (.ico), app.manifest, app.rc
src/
  main.rs                arg parse, single-instance, dispatch to tray or panel
  tray.rs                hidden window, Shell_NotifyIconW, message loop, timers, hotkey
  menu.rs                owner-drawn popup menu: build, WM_MEASUREITEM, WM_DRAWITEM
  switch.rs              apply theme (registry + broadcast), wallpaper, Rainmeter
  schedule.rs            pure logic: desired theme now, next switch instant, sun times
  settings.rs            Settings struct, load/save TOML, defaults, autostart registry
  panel.rs               Slint panel process: window placement, Mica, focus-loss close
ui/panel.slint           panel UI
```

`schedule.rs` has no Win32 calls, so it can be unit-tested.

## 5. Key Windows APIs

| Need | API |
|---|---|
| Theme | Write the DWORDs `AppsUseLightTheme` and `SystemUsesLightTheme` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`. Then call `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, "ImmersiveColorSet", SMTO_ABORTIFHUNG, 200ms)`. |
| Detect current theme / external change | Read the same registry values. Watch for `WM_SETTINGCHANGE` with `lParam == "ImmersiveColorSet"`. |
| Wallpaper | `SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, path, SPIF_UPDATEINIFILE \| SPIF_SENDCHANGE)` |
| Tray icon | `Shell_NotifyIconW` with `NOTIFYICON_VERSION_4`. Re-add the icon on the `TaskbarCreated` registered message (Explorer restart). |
| Dark menu frame | uxtheme ordinal 135 `SetPreferredAppMode(AllowDark)` + ordinal 136 `FlushMenuThemes` (undocumented, stable since 1809). Items are owner-drawn. |
| Menu rendering | `MF_OWNERDRAW` items. GDI `DrawTextW` with **Segoe UI Variable** for labels and **Segoe Fluent Icons** for glyphs (fallback: Segoe MDL2 Assets). Sizes scale by `GetDpiForWindow`. |
| Scheduling | `SetTimer` for the milliseconds until the next switch, recomputed on resume, time change, and reload. Because of the recompute, timer drift during sleep doesn't matter. |
| Resume | `WM_POWERBROADCAST` / `PBT_APMRESUMEAUTOMATIC`, **plus** `RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE)`. Modern Standby laptops often skip the resume message on lid open; display-on catches that case. Reconcile on display-on as well. Both are event-driven, with no polling. |
| Hotkey | `RegisterHotKey` (with `MOD_NOREPEAT`) |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DuskShift = "<exe path>"` |
| Panel backdrop | `DwmSetWindowAttribute`: `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`, `DWMWA_USE_IMMERSIVE_DARK_MODE`. The HWND comes from Slint through `raw-window-handle`. **The main look is a solid Win11 flyout colour.** Slint's software renderer can't produce transparent pixels, so acrylic most likely won't show through. Acrylic (`DWMSBT_TRANSIENTWINDOW`) is an optional extra: at most a 1-hour experiment, and drop it if it doesn't show. |
| Panel placement | `Shell_NotifyIconGetRect` for the icon, `MonitorFromPoint` + `GetMonitorInfoW` for the work area. Anchor the panel to the work-area corner nearest the taskbar. |
| Location | WinRT `Windows.Devices.Geolocation.Geolocator` (panel process only). One request, with a 10 s timeout. |
| Rainmeter (v2) | Install dir from the registry `HKLM\SOFTWARE\WOW6432Node\Rainmeter` (default value), falling back to `%ProgramFiles%\Rainmeter`. Run with `ShellExecuteW(Rainmeter.exe, "!LoadLayout \"<name>\"")`. |

## 6. Testing

- `schedule.rs` gets plain `#[test]` unit tests:
  - schedule windows, including the case where dark time is earlier than light time
  - manual-override expiry
  - sun times for a known city and date against published values, ±2 min
  - polar day and polar night
  - DST transition days
- Everything else is verified by hand with a short checklist in the implementation plan. Tray, menu, and panel behaviour needs a real desktop.
- Footprint is checked in Task Manager at every milestone.

## 7. Left to the builder

- Exact GDI drawing details, as long as they match `DESIGN.md`.
- How the panel window becomes borderless and handles focus loss (the winit window accessor, or subclassing the HWND).
- Icon artwork, following the rules in `DESIGN.md`.
- Error-log format. If logging is added, it goes to `%APPDATA%\DuskShift\duskshift.log`, capped at 100 KB and overwritten when full.
