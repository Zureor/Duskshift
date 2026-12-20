# Update check: design

## Intent

DuskShift should tell the user when a newer release is out and let them install it in one click,
without losing any settings. The user asked for:

1. An automatic update check when the app starts.
2. A popup notification that gives the user a choice.
3. A settings toggle for the automatic check.
4. A guarantee that installing an update keeps the older settings and preferences.

The app is meant to use almost no RAM (the user runs Docker on a laptop), so the check must cost
nothing once it is done.

## Goals

- One check after startup, only when "Check for updates automatically" is on (default: on).
- A "Check for updates" item in the tray menu for checking by hand, whatever the toggle says.
- A native Windows dialog with three buttons: **Update now**, **Later**, **Skip this version**,
  plus a link to the release page.
- **Update now** downloads the setup file from the GitHub release and runs it silently. The
  installer stops the tray, replaces the exe and starts it again.
- Settings survive every update, proven by a test that loads a real 2.1.1 settings file.

## Non-goals

- No periodic re-checks while the tray keeps running. The check happens at start only.
- No delta or background updates, and no update service or scheduled task.
- No code signing or checksum file. The download comes over HTTPS from the repo's own GitHub
  release, which is the trust boundary.

## Anti-goals

- A check that slows startup or keeps memory after it finishes.
- A dialog that blocks the tray (theme switching must keep working while it is open).
- Nagging: an offline machine, a GitHub error or a skipped version never shows anything on the
  automatic check.
- Any update path that writes to `%APPDATA%\DuskShift\settings.toml` other than the app itself.

## Approaches considered

- **A. Tray balloon.** Reuses `tray::balloon`. It cannot have buttons, so it offers no real choice.
- **B. Native Windows dialog (TaskDialog). Picked by the user.** It has real buttons, needs no new
  library and uses memory only while it is open.
- **C. Slint window in the panel style.** It looks consistent and can show full release notes,
  but a Slint window costs noticeably more RAM for a dialog seen a few times a year.
- A Windows 11 toast with buttons was dropped. It needs a COM activation handler for the buttons.

## Design

**Where it runs.** The tray spawns one short-lived thread at startup when `updates.auto_check` is
true. The thread waits 60 seconds so login and the network settle, checks, shows the dialog if
needed, and exits. The tray menu's "Check for updates" spawns the same thread with no delay. Only
one check runs at a time (an `AtomicBool`); a second click while one runs does nothing.

**The check.**
- `GET https://api.github.com/repos/Zureor/Duskshift/releases/latest` over WinHTTP
  (windows-rs feature `Win32_Networking_WinHttp`). Send a `User-Agent: DuskShift/<version>` header
  (GitHub requires one) and nothing else.
- Parse `tag_name`, `html_url` and the asset whose name is `DuskShift-Setup-<version>.exe`
  (`browser_download_url`, `size`) with `serde_json`. It is already in `Cargo.lock`, so it adds
  little.
- Compare `tag_name` without its leading `v`, as numeric `major.minor.patch`, against
  `env!("CARGO_PKG_VERSION")`. Newer wins. A tag that does not parse counts as "no update".
- Pure functions get unit tests: version parsing and comparison, and picking the setup asset from
  sample JSON.

**When nothing is shown.**
- Automatic check: offline, an HTTP error, unparseable JSON, no newer version, or the newer
  version equals `updates.skipped`. All of these are silent.
- Manual check: an error shows a small dialog, "Couldn't check for updates." If no update is
  found, it shows "DuskShift is up to date (2.x.y)." A manual check ignores `skipped`, so the user
  can still install a version they skipped.

**The dialog.** `TaskDialogIndirect` with the app icon:

```
DuskShift 2.2.0 is available
You have 2.1.1.
[ Update now ]  [ Later ]  [ Skip this version ]
See what's new          (link to html_url, opened with ShellExecuteW)
```

TaskDialog needs Common Controls v6, so `build.rs` embeds an application manifest declaring it
(winresource `set_manifest`). The manifest declares only that dependency: DPI awareness is
already set in code (`tray.rs`, `SetProcessDpiAwarenessContext`), so the manifest must not declare
it too. Check after the change that the tray menu, balloons and panel still look the same.

**The buttons.**
- **Later**: nothing. The next start checks again.
- **Skip this version**: `settings::edit` sets `updates.skipped = Some("2.2.0")`. A later, newer
  version is offered again.
- **Update now**:
  1. Download the asset to `%TEMP%\DuskShift-Setup-<version>.exe` and check that the byte count
     equals `size`. While it downloads, the dialog shows a progress bar (TaskDialog's own progress
     bar, updated from the download loop) with a Cancel button.
  2. Run it with `/SILENT /SUPPRESSMSGBOXES /NORESTART` via `ShellExecuteW`.
  3. Exit the dialog thread. The installer's `PrepareToInstall` taskkills the tray. Its `[Run]`
     postinstall entry starts the new version (postinstall entries run in silent mode because the
     entry has no `skipifsilent`).
  4. On a download error or size mismatch, delete the partial file and show "Download failed."
     with a link to the release page.

**Portable copies (user's decision: option c).** The README also offers a portable
`duskshift.exe`. Running the installer from a portable copy would make a second, installed copy
and move autostart to it, so portable users never get "Update now". The app counts as installed
when the folder of `current_exe()` equals `InstallLocation` under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6C2B1E0A-5D7F-4E2B-9A61-3F0D8C4B7E15}_is1`
(compare case-insensitively, ignoring a trailing backslash). Otherwise the dialog's first button is
**Open download page**, which opens `html_url`. Later and Skip work the same way. A portable copy
does not need the setup asset, so a release without one still counts as an update for it.
Considered and dropped: (a) leaving it, which leaves two copies; (b) swapping the portable exe in
place, which adds a second update path.

**Settings.**
- New struct `Updates { auto_check: bool /* default true */, skipped: Option<String> }`, with
  `#[serde(default)]`. A 2.1.1 file without it loads with `auto_check = true`.
- The panel gets one Switch row, "Check for updates automatically", in a small "Updates" card at
  the bottom. It also shows the current version text "DuskShift 2.x.y".
- `apply_form` sets `updates.auto_check`. `panel::save_keeping_tray_state` keeps the file's
  `updates.skipped` the same way it keeps `on_the_go.saved`, so an open panel can't erase a skip
  the dialog just saved. (Builder's call, from the review.)

**Keeping settings across updates.**
- Settings already live in `%APPDATA%\DuskShift\settings.toml`. The installer and uninstaller never
  touch that folder, and saves are atomic, so a taskkill during an update cannot half-write the
  file.
- Add the test `loads_a_2_1_1_file`: a verbatim 2.1.1 `settings.toml` (with Rainmeter, wallpaper
  and hotkey values) loads with `LoadNote::Ok` and every old value intact.
- The remaining loss path is a file the running build cannot parse. A downgrade or an unknown enum
  value triggers it, and the file is renamed to `.bak` and defaults load. Leave that behaviour (a
  renamed file is recoverable), and note in the README that the old file is kept as
  `settings.toml.bak` in that case.
- On the go: an update kills the tray without restoring, but `on_the_go.active` and `saved` stay in
  the file. The new tray picks them up and keeps On the go running, so nothing is lost.

## Left to the builder

- Exact WinHTTP call sequence, timeouts (suggest 10 s connect and receive), and buffer handling.
- Exact TaskDialog callback wiring for the progress bar.
- Wording of the tray menu item and its glyph. Follow the existing menu rows.
