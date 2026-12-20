<div align="center">

<img src="docs/images/icon.png" width="128" alt="DuskShift icon">

# DuskShift

**Light by day, dark by night. One tiny tray app for Windows 11.**

DuskShift switches the Windows theme, your wallpaper and your Rainmeter skins together:
at sunrise and sunset, on your own schedule, or with one click.
It idles at under 1 MB of RAM.

[![Download](https://img.shields.io/github/v/release/Zureor/Duskshift?label=download&style=for-the-badge&color=f4a261)](https://github.com/Zureor/Duskshift/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=for-the-badge&logo=windows11&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white)
![License](https://img.shields.io/github/license/Zureor/Duskshift?style=for-the-badge)

<img src="docs/images/demo.webp" width="820" alt="One click: the theme flips, the wallpaper cross-fades and a Rainmeter clock slides across">

<img src="docs/images/menu-light.png" width="300" alt="Tray menu, light"> <img src="docs/images/menu-dark.png" width="300" alt="Tray menu, dark">

</div>

---

## Why

Switching Windows between light and dark usually takes several tools:
one for the theme, one for the wallpaper, and Rainmeter by hand.
DuskShift combines all three, and it is built for laptops that already run heavy tools such as Docker and IDEs.

| | |
|---|---|
| **Tray app at idle** | ~0.6 MB private working set |
| **CPU between switches** | 0%: no polling, it waits on timers and Windows messages |
| **Settings panel** | a separate process that uses memory only while it is open |
| **Network** | one request to GitHub a minute after start, to check for updates (can be turned off); sunrise and sunset times are computed offline |
| **Admin rights** | never needed |

## Features

- **Three modes**
  - **Sun:** switch at sunrise and sunset for your location, with an optional offset of up to ±2 h.
  - **Schedule:** switch at the times you pick.
  - **Manual:** switch only when you ask.
- **Flips both themes:** the app theme (apps, including File Explorer) and the system theme (taskbar, Start).
- **Wallpaper per theme:** pick one image for light and one for dark. Changes cross-fade (with Windows animation effects on).
- **Power rules:** "Light while charging" and "Dark with Energy Saver" override the schedule while they apply.
- **On the go:** one switch turns on Energy Saver, dark mode and 60 Hz on the laptop screen (on battery only; plugged in, the screen keeps its usual rate). Turning it off (or exiting DuskShift) puts Energy Saver and the refresh rate back the way they were.
- **Rainmeter layouts:** loads your `DuskLight` / `DuskDark` layouts, or any layouts you choose.
- **Instant toggle:** left-click the tray icon, or press a global hotkey (default `Win+Shift+D`).
- **Native Windows 11 look:** a Fluent tray menu and a Windows 11 style settings panel. Both follow the current theme.
- **Recovers after sleep:** after sleep, a clock change or a reboot, it applies the theme you should have now.
- **Update check:** a minute after it starts, DuskShift asks GitHub whether a newer version is out, and offers **Update now**, **Later** or **Skip this version**. Turn it off in Settings, or check any time from the tray menu.
- **Plain-text settings** in `%APPDATA%\DuskShift\settings.toml`.

<div align="center">
<img src="docs/images/panel-light.png" width="330" alt="Settings panel, light"> <img src="docs/images/panel-dark.png" width="330" alt="Settings panel, dark">
</div>

## Install

1. Download **`DuskShift-Setup-x.y.z.exe`** from the [latest release](https://github.com/Zureor/Duskshift/releases/latest).
2. Run it. It installs for your account only, so it needs no admin prompt.
3. DuskShift appears in the tray. Right-click its icon and choose **Settings** to set it up.

Prefer a portable app? Download **`duskshift.exe`** from the same release and run it from anywhere.
The portable copy doesn't update itself: when a new version is out, it opens the download page instead.

**Updating keeps your settings.** They live in `%APPDATA%\DuskShift`, which the installer never touches.
If a version can't read the file (for example after going back to an older version), the file is kept as `settings.toml.bak` and defaults load.

> [!NOTE]
> The exe isn't code-signed yet, so Windows SmartScreen may warn you the first time.
> Click **More info**, then **Run anyway**.

**To uninstall:** go to Settings, then Apps, then Installed apps, find DuskShift and choose Uninstall.
Your settings file stays in `%APPDATA%\DuskShift`. Delete that folder if you don't want to keep it.

## Usage

| Action | What it does |
|---|---|
| Left-click the tray icon | Toggle light/dark now |
| Right-click the tray icon | Open the menu: mode, switch times, wallpaper, Rainmeter, settings |
| `Win+Shift+D` | Toggle from anywhere (enable it and change the keys in Settings) |
| **Settings** | Panel with every option. It closes when you click away |

A manual toggle lasts until the next scheduled switch, or until you plug in, unplug, or Energy Saver or On the go changes. After that, the rules take over again.

When several rules apply, the first one wins: **charging** (light), then **On the go** (dark), then **Energy Saver** (dark), then the **schedule**.

### Rainmeter

1. In Rainmeter, arrange your skins for light mode and save the layout as **DuskLight**.
2. Arrange them for dark mode and save that layout as **DuskDark**.
3. In DuskShift, open Settings and turn on **Switch Rainmeter**. You can pick different layouts there.

### Tip: slide and recolour a Rainmeter skin with the theme

Loading a layout reloads every skin, so skins jump into place.
For a smooth effect like the clock in the demo above, let the skin follow the Windows theme itself.
DuskShift doesn't need to be involved, and this works whether the theme changes through DuskShift or through Windows Settings.

Add this to the skin's `.ini`. Then change your text meters to `FontColor=#C#,#C#,#C#` and add `DynamicVariables=1` to each of them.

```ini
[Variables]
; Dark-mode X position. The light-mode position mirrors it on the right edge of the screen.
LeftX=65
; Slide progress from 0 (dark) to 1 (light). The skin saves it so a refresh doesn't jump.
T=0
Dir=1
; Text colour (grey level), changed with the theme
C=227

[MeasureLightMode]
Measure=Registry
RegHKey=HKEY_CURRENT_USER
RegKey=Software\Microsoft\Windows\CurrentVersion\Themes\Personalize
RegValue=AppsUseLightTheme
IfCondition=MeasureLightMode = 1
IfTrueAction=[!SetVariable Dir 1][!SetVariable C 0][!UpdateMeter *][!Redraw][!WriteKeyValue Variables T 1][!CommandMeasure MeasureShift "Stop 1"][!CommandMeasure MeasureShift "Execute 1"]
IfFalseAction=[!SetVariable Dir -1][!SetVariable C 227][!UpdateMeter *][!Redraw][!WriteKeyValue Variables T 0][!CommandMeasure MeasureShift "Stop 1"][!CommandMeasure MeasureShift "Execute 1"]

[MeasureShift]
Measure=Plugin
Plugin=ActionTimer
; About 60 frames over roughly 1 s, with an ease-in-out curve
ActionList1=Repeat Step,10,63
Step=[!SetVariable T "(Clamp(#T#+#Dir#/60,0,1))"][!Move "(#LeftX#+(2*#SCREENAREAX#+#SCREENAREAWIDTH#-#CURRENTCONFIGWIDTH#-2*#LeftX#)*#T#*#T#*(3-2*#T#))" "#CURRENTCONFIGY#"][!UpdateMeasure MeasureShift]
DynamicVariables=1
```

- **Speed:** change both `60`s. A larger number slides more slowly; keep the `Repeat` count about 3 above it.
- **Frame rate:** Rainmeter can't move a skin more often than about 60 times a second.
  Each frame moves only a few pixels, so the slide still looks smooth, even on a 120 Hz screen.
- **Colour:** it switches in one step as the slide starts.
  Fading it on every frame would mean redrawing the text each time, which makes the slide stutter.

## License

[MIT](LICENSE) © 2026 Md. Shoaib Rana
