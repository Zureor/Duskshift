# DuskShift — Product Requirements

Status: draft for approval · 2026-12-19

## 1. Why

The owner runs memory-heavy tools (Docker, IDEs) on a laptop. Switching Windows between light and dark today takes several separate tools: one for the theme, one for the wallpaper, and Rainmeter handled by hand. Existing tools either don't combine these features or use too much RAM for something that sits in the tray all day.

DuskShift is **one tiny tray app** that switches the Windows theme, the wallpaper, and (in v2) Rainmeter skins together, on a schedule or on demand, while using close to zero memory and CPU.

## 2. Users

- Primary: the owner. A Windows 11 laptop user and developer who cares about resources.
- Secondary: anyone with the same need who downloads the exe.

## 3. Goals

1. Switch the Windows app theme and system theme (taskbar, Start, apps) between light and dark.
2. Optionally change the desktop wallpaper with the theme, one image per theme.
3. Three trigger modes:
   - **Sun:** switch at sunrise and sunset for the user's location, with an optional offset.
   - **Schedule:** switch at fixed times the user picks.
   - **Manual:** switch only when the user asks.
4. Instant manual toggle from the tray: left-click the icon, or use an optional global hotkey.
5. A polished, Win11-native look: an owner-drawn Fluent tray menu and a Win11-style settings panel.
6. **Near-zero footprint** (hard requirements):
   - The tray process uses ≤ 3 MB of **private** working set while idle (Task Manager ▸ Details ▸ "Memory (active private working set)").
   - CPU use is 0% between switches. No polling: the app sleeps on timers and Windows messages.
   - The settings panel costs RAM only while it's open. Closing it frees everything (it runs as a separate process).
7. Ships as a single portable exe. No installer, no runtime, no admin rights.
8. **v2:** switch Rainmeter layouts with the theme.

## 4. Non-goals (v1)

- A different wallpaper for each monitor. Every monitor gets the same image.
- Wallpaper slideshows or folders.
- Accent colour, cursor, or app-specific theme switching.
- Installers, auto-update, telemetry, or cloud sync.
- macOS or Linux.
- Network access of any kind. Sun times are computed offline.

## 5. Anti-goals (failure even if it works)

- The tray process idles above about 3 MB, or wakes the CPU periodically.
- It looks like a Windows 7-era utility.
- The screen flickers, or the theme is re-applied when nothing changed.
- It needs elevation, or it writes outside HKCU and `%APPDATA%\DuskShift`.

## 6. Features and requirements

### 6.1 Tray icon
- A sun icon when Windows is in light mode and a moon icon in dark mode. Each is drawn to contrast with the current taskbar.
- Left-click toggles the theme.
- Right-click opens the menu.
- The tooltip shows "DuskShift — Dark until 07:00" (the current theme and the next switch).
- The icon follows theme changes made outside DuskShift too, for example in Windows Settings.

### 6.2 Tray menu (owner-drawn)
Items, top to bottom:
1. Switch to Dark / Switch to Light, with the hotkey hint if a hotkey is set
2. —
3. Mode ▸ Sunset to sunrise · Custom schedule · Manual only (radio)
4. Light at HH:MM ▸ 30-minute steps, 05:00–11:00. In Sun mode, a read-only row with today's sunrise. Hidden in Manual mode.
5. Dark at HH:MM ▸ 30-minute steps, 16:00–23:30. In Sun mode, a read-only row with today's sunset. Hidden in Manual mode.
6. —
7. Change wallpaper ✓ (checkbox)
8. Switch Rainmeter ✓ (checkbox, v2)
9. Settings…
10. Exit

When a time was set to an exact minute in the panel (e.g. 06:45), the menu row shows that time, and no step in the submenu is checked.

### 6.3 Settings panel
- Opens from Settings… as a Win11-style flyout. It slides up above the tray at the bottom-right of the screen where the taskbar is.
- It closes when it loses focus, when the user presses Esc, or when they click ✕. Then its process exits.
- Changes save immediately. There's no OK or Apply button (same as Win11 Settings).
- Contents:
  - Mode (segmented control)
  - Light time and dark time (any minute, Schedule mode)
  - Location: latitude and longitude, a "Detect location" button, and today's sunrise and sunset shown for the location (Sun mode)
  - Sun offset: −120 to +120 minutes, separate for sunrise and sunset
  - Change wallpaper toggle, plus light and dark wallpaper pickers with thumbnails
  - Switch Rainmeter toggle, plus light and dark layout dropdowns (v2)
  - Start with Windows toggle
  - Global hotkey: off by default. Default combo Win+Shift+D, which the user can change.

### 6.4 Switching rules
- In Sun or Schedule mode, the right theme for "now" is applied:
  - at startup
  - at every scheduled switch time
  - after resume from sleep or hibernate
  - after a system clock or timezone change
  - after any settings change
- A switch always sets **both** the app theme and the system theme (taskbar, Start). A mixed setup, such as a dark taskbar with light apps, gets overwritten. "Current theme" means `AppsUseLightTheme`.
- A manual toggle (click, hotkey, or menu) overrides the schedule until the next scheduled switch. Then automatic mode resumes. The override is held in memory only, so a restart drops it.
- A theme change made outside DuskShift counts as a manual override, but only when the light/dark registry values actually changed. Accent or transparency changes are ignored.
- Nothing is written if the target theme is already active. The wallpaper is set only when "Change wallpaper" is on and a file is set for that theme.
- Turning on "Change wallpaper", or picking a new image for the current theme, applies that wallpaper right away.
- In Sun mode without a location, DuskShift opens the settings panel once so the user can set it. Until then it behaves as Manual mode.
- Polar day and polar night: if the sun never sets or never rises on a day, stay light (polar day) or dark (polar night) all day.

### 6.5 Rainmeter (v2)
- When Switch Rainmeter is on, every switch runs `Rainmeter.exe !LoadLayout "<layout>"` for the new theme.
- The layout list in the panel comes from the folder names in `%APPDATA%\Rainmeter\Layouts`.
- If Rainmeter is missing, its controls are disabled with a short note, and switches skip it.

### 6.6 Startup and lifetime
- Only one instance runs. Launching it a second time opens the menu of the running instance.
- Start with Windows writes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DuskShift`.
- Settings live in `%APPDATA%\DuskShift\settings.toml`. A missing or broken file means defaults, and a broken file is kept as `settings.toml.bak`.

## 7. Defaults

| Setting | Default |
|---|---|
| Mode | Schedule |
| Light at / Dark at | 07:00 / 19:00 |
| Sun offsets | 0 / 0 |
| Change wallpaper | off (no images set yet) |
| Switch Rainmeter | off |
| Start with Windows | off |
| Hotkey | off |

## 8. Success criteria

- The owner uses it daily and has uninstalled the other tools.
- The tray process is ≤ 3 MB private working set after 24 hours of running (measured as found, not right after a trim), and averages 0.0% CPU.
- A switch (theme + wallpaper) completes in under 1 second.
- The exe is ≤ 8 MB.

## 9. Releases

- **v1:** tray, menu, settings panel, theme, wallpaper, all three modes, hotkey, autostart.
- **v2:** Rainmeter layout switching.

## 10. Platform

- Windows 11 (22H2+) is the target and the only tested OS.
- Windows 10 may run with a plainer look (no Mica, older icon font), but it isn't supported.
