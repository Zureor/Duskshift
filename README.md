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
| **Network** | none: sunrise and sunset times are computed offline |
| **Admin rights** | never needed |

## Features

- **Three modes**
  - **Sun:** switch at sunrise and sunset for your location, with an optional offset of up to ±2 h.
  - **Schedule:** switch at the times you pick.
  - **Manual:** switch only when you ask.
- **Flips both themes:** the app theme (apps, including File Explorer) and the system theme (taskbar, Start).
- **Wallpaper per theme:** pick one image for light and one for dark.
- **Rainmeter layouts:** loads your `DuskLight` / `DuskDark` layouts, or any layouts you choose.
- **Instant toggle:** left-click the tray icon, or press a global hotkey (default `Win+Shift+D`).
- **Native Windows 11 look:** a Fluent tray menu and a Windows 11 style settings panel. Both follow the current theme.
- **Recovers after sleep:** after sleep, a clock change or a reboot, it applies the theme you should have now.
- **Plain-text settings** in `%APPDATA%\DuskShift\settings.toml`.

<div align="center">
<img src="docs/images/panel-light.png" width="330" alt="Settings panel, light"> <img src="docs/images/panel-dark.png" width="330" alt="Settings panel, dark">
</div>

## Install

1. Download **`DuskShift-Setup-x.y.z.exe`** from the [latest release](https://github.com/Zureor/Duskshift/releases/latest).
2. Run it. It installs for your account only, so it needs no admin prompt.
3. DuskShift appears in the tray. Right-click its icon and choose **Settings** to set it up.

Prefer a portable app? Download **`duskshift.exe`** from the same release and run it from anywhere.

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

A manual toggle lasts until the next scheduled switch. After that, the schedule takes over again.

### Rainmeter

1. In Rainmeter, arrange your skins for light mode and save the layout as **DuskLight**.
2. Arrange them for dark mode and save that layout as **DuskDark**.
3. In DuskShift, open Settings and turn on **Switch Rainmeter**. You can pick different layouts there.

## Build from source

You need Rust 1.99 or later (edition 2024) and Windows 11.

```powershell
cargo build --release          # target\release\duskshift.exe
cargo test
```

To build the installer, install [Inno Setup 6](https://jrsoftware.org/isinfo.php), then run:

```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer\duskshift.iss   # dist\DuskShift-Setup-<version>.exe
```

The product, design and architecture notes are in [`docs/`](docs).

## Built with

[Rust](https://www.rust-lang.org/) · [windows-rs](https://github.com/microsoft/windows-rs) (plain Win32 for the tray) ·
[Slint](https://slint.dev/) (settings panel) · [sunrise](https://crates.io/crates/sunrise) · [Inno Setup](https://jrsoftware.org/isinfo.php)

## License

[MIT](LICENSE) © 2026 Md. Shoaib Rana
