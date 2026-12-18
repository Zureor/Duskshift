# DuskShift — App Flow

Status: draft for approval · 2026-12-19

## 1. Launch

```
duskshift.exe [--settings]
│
├─ --settings ─▶ Panel flow (§6)
│
└─ no args
   ├─ mutex Local\DuskShift.Tray exists?
   │    yes ─▶ FindWindowW("DuskShiftTray") ─▶ PostMessage WM_APP_SHOW_MENU ─▶ exit
   │    no  ─▶ continue
   ├─ SetPreferredAppMode(AllowDark); register window class "DuskShiftTray"; create hidden window
   ├─ load settings.toml (missing ─▶ defaults; broken ─▶ rename to .bak, defaults)
   ├─ add tray icon (shape and colour from current registry theme)
   ├─ register hotkey if enabled (failure ─▶ disable in memory, show balloon once)
   ├─ Reconcile (§3)
   ├─ first run in Sun mode with no location ─▶ spawn panel once (§6)
   └─ message loop (GetMessageW — blocks, 0% CPU)
```

## 2. Events the tray reacts to

| Event | Action |
|---|---|
| Tray left-click (`NIN_SELECT` / `WM_LBUTTONUP`) | Manual toggle (§4) |
| Tray right-click (`WM_CONTEXTMENU`) or `WM_APP_SHOW_MENU` | Show menu (§5) |
| `WM_HOTKEY` | Manual toggle (§4) |
| `WM_TIMER` (switch timer) | Clear the override, then Reconcile |
| `WM_POWERBROADCAST` / `PBT_APMRESUMEAUTOMATIC` | Reconcile |
| `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE` with `GUID_CONSOLE_DISPLAY_STATE` = on | Reconcile (covers Modern Standby wakes) |
| `WM_APP_GET_STATE` (from panel) | Return the packed state (`TECH_STACK.md` §3) |
| `WM_TIMECHANGE` | Reconcile |
| `WM_SETTINGCHANGE` "ImmersiveColorSet" | Re-read the theme registry values. If they're unchanged since the last read, ignore the message: it was an accent or transparency change. If they changed and DuskShift didn't cause it, update the icon and treat it as a manual override (§4, without writing anything). |
| `WM_APP_RELOAD` (from panel) | Reload settings, re-register the hotkey, update autostart, then Reconcile |
| `TaskbarCreated` (Explorer restart) | Re-add the tray icon |
| Menu ▸ Exit | Remove the icon, unregister the hotkey, `PostQuitMessage` |

## 3. Reconcile (the core loop)

```
Reconcile():
  if mode == Manual:            kill timer; update tooltip; return
  if mode == Sun and no location: treat as Manual; return
  now      = local now
  desired  = schedule::desired_theme(settings, now)
  next     = schedule::next_switch(settings, now)          // local instant
  if override is set and now < override.until:
       desired = override.theme
  else:
       override = none
  Apply(desired)
  SetTimer(ms until next, capped at 24 h)                  // re-armed each Reconcile
  update tooltip "<Theme> until <next HH:MM>"
```

`schedule.rs`, all pure functions:
- **Schedule mode:** light if `light_at <= now < dark_at`. If `dark_at < light_at` (the window wraps midnight), it's light outside `[dark_at, light_at)`.
- **Sun mode:**
  - light from `sunrise + sunrise_offset` to `sunset + sunset_offset`, using today's sun times
  - the next switch can fall on tomorrow, so compute tomorrow's sun times when needed
  - polar day: light all day; polar night: dark all day. The next check is the next local midnight.
- `next_switch` is always strictly after `now`.
- The 24 h timer cap means a long day re-checks itself even if something was missed.

## 4. Manual toggle

```
target   = opposite of current registry theme
Apply(target)
if mode != Manual:
     override = { theme: target, until: schedule::next_switch(settings, now) }
     the tooltip shows "<Theme> until <until HH:MM>"
```

When the timer fires at `until`, the override clears and Reconcile applies the scheduled theme. The override lives in memory only.

## 5. Menu

```
build menu from current settings + theme   (owner-draw items; see DESIGN.md §2)
SetForegroundWindow(tray hwnd)             (so the menu closes on outside click)
cmd = TrackPopupMenuEx(..., TPM_RETURNCMD | TPM_RIGHTBUTTON)
PostMessage(hwnd, WM_NULL)
destroy menu; trim working set
handle cmd:
  Switch           ─▶ Manual toggle (§4)
  Mode X           ─▶ settings.mode = X; save; Reconcile
  Light/Dark at T  ─▶ settings.light_at/dark_at = T; save; Reconcile
  Change wallpaper ─▶ flip; save; if now on ─▶ ApplyWallpaper(current theme)
  Switch Rainmeter ─▶ flip; save   (v2, same rule)
  Settings…        ─▶ spawn "duskshift.exe --settings" (CreateProcessW, no wait)
  Exit             ─▶ quit
```

The tray saves `settings.toml` itself for menu changes (atomic write, same as the panel).

## 6. Settings panel process

```
duskshift.exe --settings
├─ mutex Local\DuskShift.Settings exists? ─▶ bring the existing panel to the front; exit
├─ load settings.toml
├─ build the Slint window (fluent style, borderless, 360 wide)
├─ apply DWM: rounded corners, acrylic (fallback: solid), dark title attribute
├─ place it in the work-area corner nearest the tray icon
├─ show; play the open animation
├─ on every valid edit:
│     write settings.toml atomically
│     PostMessage(FindWindowW("DuskShiftTray"), WM_APP_RELOAD)
│     (no tray window found ─▶ ignore; the next tray start reads the file)
├─ "Switch now" ─▶ PostMessage(tray, WM_APP_TOGGLE)   (tray does §4)
├─ "Detect location" ─▶ Geolocator (10 s timeout) ─▶ fill lat/lon ─▶ save
└─ focus lost / Esc / ✕ ─▶ exit process (all panel memory freed)
```

The tray also handles `WM_APP_TOGGLE` (the same as a manual toggle).

## 7. Apply(theme)

```
current = read AppsUseLightTheme, SystemUsesLightTheme
if current == theme (both values):  skip the theme and Rainmeter steps   // no flicker, no work
ApplyWallpaper(theme) runs on its own and is also called directly:
  - when "Change wallpaper" is turned on
  - when the image for the current theme changes (tray handles this on WM_APP_RELOAD by comparing old and new settings)
  It skips the wallpaper if the path equals the last applied path.
set the guard flag "self_change" (so the WM_SETTINGCHANGE we cause isn't treated as external)
write both registry DWORDs
SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, "ImmersiveColorSet", SMTO_ABORTIFHUNG, 200)
if change_wallpaper and file set for theme and file exists:
     SystemParametersInfoW(SPI_SETDESKWALLPAPER, …)
     (missing file ─▶ skip, show balloon once per session)
if switch_rainmeter and Rainmeter found:            (v2)
     ShellExecuteW Rainmeter.exe !LoadLayout "<layout for theme>"
update tray icon + tooltip
trim working set
```

The guard flag clears when the first matching `WM_SETTINGCHANGE` arrives, or after 2 s, whichever comes first.

## 8. settings.toml

```toml
mode = "schedule"            # "sun" | "schedule" | "manual"
light_at = "07:00"
dark_at  = "19:00"
start_with_windows = false   # mirrored to HKCU Run on every save

[sun]
lat = 23.81
lon = 90.41
sunrise_offset_min = 0
sunset_offset_min  = 0

[wallpaper]
enabled = false
light = 'C:\Users\me\Pictures\day.jpg'
dark  = 'C:\Users\me\Pictures\night.jpg'

[rainmeter]                  # v2
enabled = false
light_layout = "DuskLight"
dark_layout  = "DuskDark"

[hotkey]
enabled = false
combo = "Win+Shift+D"
```

Unknown keys are ignored. Missing keys take their defaults (`#[serde(default)]`).

## 9. Errors

| Failure | Behaviour |
|---|---|
| Registry write fails | Balloon `Couldn't change the theme.` once; keep running |
| Wallpaper file missing | Skip the wallpaper; balloon once per session |
| Hotkey taken | Disable the hotkey in memory; the panel shows the error |
| Location detect fails | Panel inline message (see `DESIGN.md`) |
| `settings.toml` unreadable | Rename to `.bak`; use defaults; balloon once |
| Panel spawn fails | Balloon `Couldn't open settings.` |
