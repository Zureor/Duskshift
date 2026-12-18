# DuskShift v1 (+v2 Rainmeter) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a single-exe Windows tray app that switches the light/dark theme and wallpaper (v2: Rainmeter layouts) on a sun or fixed schedule, or on demand, with a tray process that idles at ≤ 3 MB.

**Architecture:**
- The tray process is plain Win32 via `windows-rs`: a hidden top-level window, an owner-drawn menu, and timers. It sleeps in `GetMessageW` between events.
- The settings panel is the same exe run with `--settings`. It's a Slint (fluent style, software renderer) process that exits on close.
- The two processes talk only through `settings.toml` and four `WM_APP+n` messages.
- All schedule maths lives in the pure `schedule.rs`.

**Tech Stack:** Rust stable (edition 2024), `windows`, `slint` + `slint-build`, `serde` + `toml`, `sunrise` (pinned), `chrono` (no default features; `clock`, `std`), `embed-resource`. Dev-only: `chrono-tz`.

**Spec:**
- `docs/PRD.md`
- `docs/TECH_STACK.md`
- `docs/DESIGN.md`
- `docs/APP_FLOW.md`

Read all four before starting any task. Section references below (e.g. "APP_FLOW §3") point into them.

## Global Constraints

- **Footprint:** the tray process idles at ≤ 3 MB **private** working set (Task Manager ▸ Details ▸ "Memory (active private working set)"), with 0% CPU between switches. No polling, and no threads besides the main message loop.
- **Tray process isolation:** the tray process never calls Slint or WinRT code.
- **Writes:** only under `HKCU` and `%APPDATA%\DuskShift`. No elevation.
- **Release profile:** `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`. Plus `#![windows_subsystem = "windows"]`.
- **Exe size:** ≤ 8 MB.
- **Dependencies:** only those listed under Tech Stack. Any addition needs a reason written in `TECH_STACK.md`.
- **Platform:** Windows 11 22H2+ is the target. Win10 isn't tested.
- **Copy:** sentence case, no exclamation marks, 24-hour times. Error strings exactly as written in `DESIGN.md` §3 and `APP_FLOW.md` §9.
- **Every switch sets both** `AppsUseLightTheme` and `SystemUsesLightTheme`. "Current theme" = `AppsUseLightTheme`.
- **Window class and mutexes:** window class `DuskShiftTray`; mutexes `Local\DuskShift.Tray` and `Local\DuskShift.Settings`.
- **Messages:**

  | Message | Value |
  |---|---|
  | `WM_APP_SHOW_MENU` | `WM_APP + 1` |
  | `WM_APP_RELOAD` | `WM_APP + 2` |
  | `WM_APP_GET_STATE` | `WM_APP + 3` |
  | `WM_APP_TOGGLE` | `WM_APP + 4` |
  | `WM_APP_TRAY` (icon callback) | `WM_APP + 5` |

## Review Focus

1. **The laptop is asleep across a switch time** (lid closed at 18:00, opened at 21:00 on a Modern Standby machine). Expected: the dark theme is applied within a second of the screen turning on. → Task 1 test `desired_theme_any_instant_after_gap`, plus the manual step in Task 4.
2. **The wallpaper file was moved or deleted.** Expected: the theme still switches, the wallpaper is skipped, and one balloon appears per session with no crash. → Task 3 test `apply_wallpaper_missing_file_is_err_not_panic`.
3. **A hand-edited `settings.toml` has semantically bad values** (`lat = 200`, `dark_at = "25:00"`). Expected: a bad time makes the file unparseable, so it's backed up to `.bak` and defaults are used. A bad lat/lon means "no location". → Task 2 tests `broken_time_backs_up_and_defaults` and `out_of_range_lat_means_no_location`.
4. **A schedule switch time falls inside a DST gap or overlap** (e.g. `light_at = "01:30"` on Europe/London's spring-forward day). Expected: a gap moves the switch forward to the first valid minute; an overlap uses the earlier instant. → Task 1 test `dst_gap_and_overlap`.
5. **Explorer restarts or crashes.** Expected: the tray icon comes back with the right sun/moon shape. → Task 4 manual step (`taskkill /f /im explorer.exe`, then `start explorer`).

---

### Task 1: Project scaffold + `schedule.rs` (pure logic)

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `src/main.rs` (stub), `src/schedule.rs`

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum Theme { Light, Dark }
  impl Theme { pub fn flip(self) -> Theme }
  #[derive(Clone, Debug, PartialEq)] pub enum Rules {
      Schedule { light_at: NaiveTime, dark_at: NaiveTime },
      Sun { lat: f64, lon: f64, sunrise_offset_min: i32, sunset_offset_min: i32 },
  }
  pub enum SunDay<Tz: TimeZone> { Normal { rise: DateTime<Tz>, set: DateTime<Tz> }, PolarDay, PolarNight }
  pub fn sun_day<Tz: TimeZone>(lat: f64, lon: f64, date: NaiveDate, tz: &Tz) -> SunDay<Tz>
  pub fn desired_theme<Tz: TimeZone>(rules: &Rules, now: &DateTime<Tz>) -> Theme
  pub fn next_switch<Tz: TimeZone>(rules: &Rules, now: &DateTime<Tz>) -> DateTime<Tz>   // strictly > now
  pub fn local_instant<Tz: TimeZone>(date: NaiveDate, t: NaiveTime, tz: &Tz) -> DateTime<Tz> // DST-safe
  ```

- [ ] **Step 1: `git init`, then create the crate.**
  - Run `cargo init --name duskshift`.
  - Add the release profile and dependencies from Global Constraints. Pin `sunrise` to an exact version (`=x.y.z`, the latest at build time). Add `chrono-tz` under `[dev-dependencies]`.
  - `.gitignore`: `/target`.
  - `main.rs`: `mod schedule; fn main() {}`.

- [ ] **Step 2: Write the failing tests in `src/schedule.rs` (`#[cfg(test)] mod tests`).**
  - `schedule_basic`: rules 07:00/19:00 in `FixedOffset::east(6h)`.
    - 06:59 → Dark; 07:00 → Light; 18:59 → Light; 19:00 → Dark.
    - `next_switch` at 12:00 = 19:00 the same day; at 20:00 = 07:00 the next day.
  - `schedule_wraps_midnight`: light_at 22:00, dark_at 06:00.
    - 23:00 → Light; 03:00 → Light; 12:00 → Dark.
  - `desired_theme_any_instant_after_gap`: rules 07:00/19:00. Start from `now = 18:00`, then evaluate `desired_theme` at `21:00` with no state in between → Dark. The function must depend only on `now`.
  - `next_switch_is_strictly_after_now`: at exactly 07:00, `next_switch` = 19:00.
  - `dst_gap_and_overlap` (`chrono_tz::Europe::London`):
    - `local_instant(2026-03-29, 01:30)` → 02:00 BST (01:00 UTC).
    - `local_instant(2026-10-25, 01:30)` → the earlier instant (00:30 UTC).
  - `sun_normal_day`: lat 51.4769, lon 0.0 (Greenwich), 2026-03-20, tz UTC. Rise and set within ±2 min of the NOAA Solar Calculator values (gml.noaa.gov/grad/solcalc). Look them up once and hard-code them in the test with a comment citing the source.
  - `sun_polar`: Tromsø lat 69.65, lon 18.96, tz `Europe::Oslo`.
    - 2026-12-21 → `PolarNight`; 2026-06-21 → `PolarDay`.
    - `desired_theme` at noon: Dark on 12-21, Light on 06-21.
    - `next_switch` at noon on 12-21 = the next local midnight.
  - `sun_offsets`: Greenwich equinox with sunset_offset −30. At (set − 20 min) → Dark.

- [ ] **Step 3: Run `cargo test schedule`.** Expected: compile errors or FAIL.

- [ ] **Step 4: Implement the signatures above.**
  - `local_instant`: `tz.from_local_datetime`.
    - `Single` → it.
    - `Ambiguous(a, _)` → `a`.
    - `None` → step forward 1 minute at a time, up to 180, until valid.
  - `sun_day`: wraps the pinned `sunrise` crate. If that version can't signal "no event" for polar dates (the `sun_polar` test shows this), replace it with a hand-written NOAA algorithm in the same function, and remove the crate.
  - **Sun mode:**
    - `rise' = rise + sunrise_offset`, `set' = set + sunset_offset`. Light iff `rise' <= now < set'`. If `rise' >= set'`, the day counts as dark.
    - `next_switch`: the smallest of today's and tomorrow's `{rise', set'}` that is `> now`.
    - Polar: the next local midnight.

- [ ] **Step 5: Run `cargo test schedule`.** Expected: all pass.

- [ ] **Step 6: Commit:** `feat: schedule logic for sun and fixed-time modes`.

---

### Task 2: `settings.rs` (TOML, defaults, hotkey parse, autostart)

**Files:**
- Create: `src/settings.rs`
- Modify: `src/main.rs` (`mod settings;`)

**Interfaces:**
- Consumes: `schedule::Rules`.
- Produces:
  ```rust
  #[derive(Serialize, Deserialize, Clone, PartialEq, Debug)] #[serde(default)]
  pub struct Settings { pub mode: Mode, pub light_at: NaiveTime, pub dark_at: NaiveTime,   // "HH:MM" via serde with
      pub start_with_windows: bool, pub sun: Sun, pub wallpaper: Wallpaper,
      pub rainmeter: Rainmeter, pub hotkey: Hotkey }
  #[serde(rename_all = "lowercase")] pub enum Mode { Sun, Schedule, Manual }
  pub struct Sun { pub lat: Option<f64>, pub lon: Option<f64>, pub sunrise_offset_min: i32, pub sunset_offset_min: i32 }
  pub struct Wallpaper { pub enabled: bool, pub light: Option<PathBuf>, pub dark: Option<PathBuf> }
  pub struct Rainmeter { pub enabled: bool, pub light_layout: String, pub dark_layout: String }
  pub struct Hotkey { pub enabled: bool, pub combo: String }
  pub enum LoadNote { Ok, Missing, BackedUp }
  pub fn default_path() -> PathBuf                                    // %APPDATA%\DuskShift\settings.toml
  pub fn load(path: &Path) -> (Settings, LoadNote)
  pub fn save(path: &Path, s: &Settings) -> std::io::Result<()>       // temp file + rename; creates dir
  impl Settings { pub fn rules(&self) -> Option<Rules> }              // None: Manual, or Sun without valid lat/lon
  pub fn parse_combo(s: &str) -> Option<(u32, u32)>                   // (MOD_* flags, VK code)
  pub fn set_autostart(on: bool) -> windows::core::Result<()>
  ```
  Defaults are as in PRD §7: Schedule, 07:00/19:00, offsets 0, everything off, combo `"Win+Shift+D"`, Rainmeter layouts `"DuskLight"`/`"DuskDark"`.

- [ ] **Step 1: Write the failing tests.** All of them use a fresh directory under `std::env::temp_dir()`.
  - `defaults_roundtrip`: `save(default)`, then `load` → equals the default, with `LoadNote::Ok`.
  - `missing_file_gives_defaults`: → `(default, Missing)`.
  - `missing_keys_take_defaults`: the file contains only `mode = "sun"` → mode Sun, everything else default.
  - `broken_time_backs_up_and_defaults`: the file has `dark_at = "25:00"` → `(default, BackedUp)`. `settings.toml.bak` exists with the original bytes.
  - `out_of_range_lat_means_no_location`: Sun mode with lat 200, lon 10 → `rules()` is `None`. With lat 23.81, lon 90.41 → `Some(Rules::Sun{..})`.
  - `manual_has_no_rules`: → `None`.
  - `parse_combo_cases`:
    - `"Win+Shift+D"` → `(MOD_WIN|MOD_SHIFT|MOD_NOREPEAT, 0x44)`
    - `"Ctrl+Alt+F12"` → `(MOD_CONTROL|MOD_ALT|MOD_NOREPEAT, VK_F12)`
    - `"D"` → `None` (needs Win, Ctrl or Alt)
    - `"Shift+D"` → `None`
    - `""` → `None`

- [ ] **Step 2: Run `cargo test settings`.** Expected: FAIL.

- [ ] **Step 3: Implement.**
  - `set_autostart` writes or deletes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DuskShift` = `"<current_exe>"` (quoted). It has no unit test; it's checked by hand in Task 6.

- [ ] **Step 4: Run `cargo test`.** Expected: all pass.

- [ ] **Step 5: Commit:** `feat: settings file, defaults, hotkey parsing`.

---

### Task 3: `switch.rs` (theme + wallpaper application)

**Files:**
- Create: `src/switch.rs`
- Modify: `src/main.rs`

**Interfaces:**
- Consumes: `schedule::Theme`.
- Produces:
  ```rust
  pub fn read_theme() -> (Theme /*apps*/, Theme /*system*/)
  pub fn apply_theme(t: Theme) -> windows::core::Result<bool>   // Ok(false) if both values already match: no write, no broadcast
  pub fn apply_wallpaper(path: &Path) -> Result<(), WallpaperError>   // enum WallpaperError { Missing, Api(windows::core::Error) }
  pub fn trim_working_set()
  ```

- [ ] **Step 1: Write the tests.**
  - `apply_wallpaper_missing_file_is_err_not_panic`: path `temp_dir()/nope.jpg` → `Err(WallpaperError::Missing)`.
  - `#[ignore] real_theme_roundtrip`:
    - Read the current theme, apply the flip, assert `read_theme()` gives the flip for both values.
    - `apply_theme(same)` returns `Ok(false)`.
    - Restore the original.

- [ ] **Step 2: Run `cargo test switch`.** Expected: FAIL.

- [ ] **Step 3: Implement.** Use the APIs in TECH_STACK §5 (registry DWORDs, `SendMessageTimeoutW` with `ImmersiveColorSet` and 200 ms, `SystemParametersInfoW(SPI_SETDESKWALLPAPER, …, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)`).
  - `trim_working_set` = `SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX)`.

- [ ] **Step 4: Run the tests.**
  - `cargo test switch` → pass.
  - `cargo test switch -- --ignored` → pass, and the taskbar and apps visibly flip and then return.

- [ ] **Step 5: Commit:** `feat: apply theme and wallpaper`.

---

### Task 4: Tray process (window, icon, reconcile loop, events)

**Files:**
- Create: `src/tray.rs`, `build.rs`, `res/app.rc`, `res/app.manifest`, and `res/sun-light.ico`, `res/sun-dark.ico`, `res/moon-light.ico`, `res/moon-dark.ico` (16/20/24/32 px, per DESIGN §1)
- Modify: `src/main.rs`, `Cargo.toml` (`[build-dependencies] embed-resource`)

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces:
  ```rust
  pub const WM_APP_SHOW_MENU: u32 = WM_APP + 1;  // …RELOAD +2, GET_STATE +3, TOGGLE +4, TRAY +5
  pub fn run() -> !                                    // tray entry
  pub struct State { pub settings: Settings, pub override_: Option<(Theme, DateTime<Local>)>,
      pub last_theme: (Theme, Theme), pub self_change_until: Option<Instant>,
      pub hotkey_failed: bool, pub last_wallpaper: Option<PathBuf> }   // thread_local RefCell
  pub fn reconcile(st: &mut State, hwnd: HWND)
  pub fn manual_toggle(st: &mut State, hwnd: HWND)
  pub fn pack_state(dark: bool, override_active: bool, hotkey_failed: bool, next_min: Option<u16>) -> isize
  pub fn unpack_state(v: isize) -> (bool, bool, bool, Option<u16>)
  ```
  `main.rs` dispatches: with `--settings`, run `panel::run()` (Task 6; a stub that exits until then); otherwise `tray::run()`.

- [ ] **Step 1: Write the failing test `pack_unpack_roundtrip`.**
  - `(true, false, true, Some(1140))` and `(false, true, false, None)` survive `unpack(pack(..))`.
  - `None` is encoded as `0xFFFF` in bits 8–23.

- [ ] **Step 2: Run `cargo test tray`.** Expected: FAIL.

- [ ] **Step 3: Implement `tray.rs`** per APP_FLOW §1–§4 and §7.
  - The window is hidden top-level `WS_POPUP`, never message-only.
  - Single-instance: create the mutex. If it already exists, post `WM_APP_SHOW_MENU` to `FindWindowW("DuskShiftTray")` and exit.
  - Register for `TaskbarCreated` and for `RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE)`.
  - Use `NOTIFYICON_VERSION_4`.
  - The tooltip follows DESIGN §1.
  - External-change detection compares registry values against `last_theme`, with the `self_change_until` 2 s guard.
  - The right-click menu is temporary: a stock `TrackPopupMenuEx` with only "Exit". Task 5 replaces it.
  - `build.rs`: `embed_resource::compile("res/app.rc")`. The manifest sets PerMonitorV2 and Common Controls v6.

- [ ] **Step 4: Run `cargo test`.** Expected: all pass.

- [ ] **Step 5: Manual check** (`cargo build --release`, then run `target\release\duskshift.exe`):
  - [ ] The icon appears with the correct shape and colour. Left-click toggles the theme, and the icon changes.
  - [ ] A second launch doesn't add a second icon.
  - [ ] Changing the theme in Windows Settings updates the icon. Changing only the accent colour doesn't create an override (the tooltip stays the same).
  - [ ] Set `light_at`/`dark_at` in `settings.toml` to 2 minutes from now and restart the tray: the switch happens on time.
  - [ ] Sleep the laptop across a switch time, then wake it: the correct theme appears within 1 s of the screen turning on.
  - [ ] `taskkill /f /im explorer.exe`, then `start explorer`: the icon returns.
  - [ ] **Footprint:** the Task Manager private working set is ≤ 3 MB after 5 minutes idle. CPU stays at 0.0%. Record the figure in the commit message.

- [ ] **Step 6: Commit:** `feat: tray process with reconcile loop` (include the measured MB).

---

### Task 5: Owner-drawn menu + hotkey

**Files:**
- Create: `src/menu.rs`
- Modify: `src/tray.rs` (replace the temporary menu, handle `WM_MEASUREITEM`/`WM_DRAWITEM`/`WM_HOTKEY`)

**Interfaces:**
- Consumes: `State`, `manual_toggle`, `reconcile`, `settings::{save, parse_combo}`, `switch::apply_wallpaper`.
- Produces:
  ```rust
  #[repr(u16)] pub enum Cmd { Toggle = 1, ModeSun, ModeSchedule, ModeManual, Wallpaper, Rainmeter, Settings, Exit,
      LightAtBase = 100 /* +index of 30-min step */, DarkAtBase = 200 }
  pub fn show(st: &State, hwnd: HWND) -> Option<Cmd>      // builds, tracks, destroys; returns the command
  pub fn measure(mis: &mut MEASUREITEMSTRUCT, hwnd: HWND)
  pub fn draw(dis: &DRAWITEMSTRUCT)
  pub fn light_steps() -> Vec<NaiveTime>                  // 05:00..=11:00 step 30
  pub fn dark_steps() -> Vec<NaiveTime>                   // 16:00..=23:30 step 30
  ```

- [ ] **Step 1: Write the failing test `steps_ranges`.**
  - `light_steps()` has 13 entries, from 05:00 to 11:00.
  - `dark_steps()` has 16 entries, from 16:00 to 23:30.

- [ ] **Step 2: Run `cargo test menu`.** Expected: FAIL.

- [ ] **Step 3: Implement.**
  - Rows, metrics, colours, glyphs and mode variants exactly as DESIGN §2.
  - Call `SetPreferredAppMode(AllowDark)` (uxtheme ordinal 135) and `FlushMenuThemes` (ordinal 136) through `GetProcAddress` by ordinal. Call them once at startup and again after each theme change.
  - Set the menu background through `SetMenuInfo(MIM_BACKGROUND | MIM_APPLYTOSUBMENUS)`.
  - Command handling follows APP_FLOW §5. Settings is a stub until Task 6.
  - Hotkey: register on start and on reload when enabled. On failure, set `hotkey_failed = true`. `WM_HOTKEY` calls `manual_toggle`.

- [ ] **Step 4: Run `cargo test`.** Expected: all pass.

- [ ] **Step 5: Manual check:**
  - [ ] The menu matches DESIGN §2 in light and in dark mode, at 100%, 125% and 150% scale. Compare it side by side with the PowerToys menu.
  - [ ] Picking times and modes updates `settings.toml`, and the tooltip shows the new next switch.
  - [ ] In Sun mode, rows 3–4 are info rows. In Manual mode they're hidden.
  - [ ] Turning Change wallpaper on with a file set applies the wallpaper immediately.
  - [ ] Enabling the hotkey in the file and reloading (restart the tray): Win+Shift+D toggles.
  - [ ] Footprint is still ≤ 3 MB after opening and closing the menu 10 times.

- [ ] **Step 6: Commit:** `feat: owner-drawn Fluent tray menu and global hotkey`.

---

### Task 6: Settings panel (Slint process)

**Files:**
- Create: `src/panel.rs`, `ui/panel.slint`
- Modify: `build.rs` (`slint_build::compile_with_config("ui/panel.slint", CompilerConfiguration::new().with_style("fluent".into()))`), `Cargo.toml`, `src/main.rs`, `src/tray.rs` (handle `WM_APP_GET_STATE`, `WM_APP_TOGGLE`, spawn + `AllowSetForegroundWindow`, wallpaper-change detection on reload)

**Interfaces:**
- Consumes:
  - `settings::{load, save, default_path, parse_combo, set_autostart}`
  - `tray::{WM_APP_*, unpack_state}`
  - `schedule::sun_day` (to show today's sunrise and sunset)
- Produces: `pub fn run()` in `panel.rs`, which returns when the panel closes; then the process exits.

- [ ] **Step 1: Implement the panel shell.**
  - Single-panel mutex. If a panel is already open, bring it to the front and exit.
  - Borderless window, 360 wide.
  - DWM round corners, solid background (DESIGN §3).
  - Placement via `Shell_NotifyIconGetRect` and the monitor work area.
  - Open animation: 16 px slide + fade, 167 ms.
  - Close on focus loss, Esc or ✕, **except** while `busy` is true. `busy` is set during the file dialog, location detection, and hotkey capture.

- [ ] **Step 2: Implement the controls and IPC.**
  - Layout and validation as DESIGN §3.
  - Every valid edit runs `save`, then posts `WM_APP_RELOAD`.
  - The status line comes from `SendMessageTimeoutW(tray, WM_APP_GET_STATE)` on open and after every post. "Switch now" posts `WM_APP_TOGGLE`.
  - Start with Windows calls `set_autostart`. The tray also calls `set_autostart` on reload, so it stays in step with the file.
  - Browse uses `IFileOpenDialog`.

- [ ] **Step 3: Implement Detect location and hotkey capture.**
  - Detect location: WinRT `Geolocator` with a 10 s timeout. On failure, show the exact failure message from DESIGN §3.
  - Hotkey capture: validate the combo with `parse_combo`. After saving, read `hotkey_failed` from GET_STATE and show `That shortcut is taken by another app.` when it's set.

- [ ] **Step 4: Run `cargo test`.** Expected: all pass (no new unit tests; panel logic is UI).

- [ ] **Step 5: Manual check:**
  - [ ] The panel opens above the tray with the animation, in light and dark mode.
  - [ ] Clicking outside closes it, and the process is gone from Task Manager.
  - [ ] The file dialog, location detection, and hotkey capture don't close it.
  - [ ] Each control changes behaviour in the tray within 1 s.
  - [ ] Picking Sun mode with no location on first run opens the panel by itself, in front of other windows.
  - [ ] The Start with Windows toggle writes and removes the Run value. Sign out and back in: DuskShift starts.
  - [ ] **Footprint gate:** with the panel linked in, the tray is **still ≤ 3 MB** after 5 minutes idle. If it isn't, split the panel into `duskshift-settings.exe` (TECH_STACK §3 risk). Keep the code, change only the entry points and the spawn path, then re-measure.
  - [ ] The panel uses ≤ 40 MB while open. Exe size is ≤ 8 MB.

- [ ] **Step 6: Commit:** `feat: Win11-style settings panel` (include the tray MB, panel MB, and exe size).

---

### Task 7: Error handling + release check

**Files:**
- Modify: `src/tray.rs`, `src/switch.rs`

**Interfaces:**
- Consumes: everything above.
- Produces: `fn balloon(hwnd: HWND, text: &str)` in `tray.rs`, plus a once-per-session flag per error kind.

- [ ] **Step 1: Wire every row of APP_FLOW §9** with the exact strings:
  - `Couldn't change the theme.`
  - `Couldn't open settings.`
  - a balloon for a missing wallpaper
  - a balloon when `settings.toml` was backed up

- [ ] **Step 2: Release check** (`cargo build --release`):
  - [ ] Delete a wallpaper file and switch: the theme still flips, one balloon appears, and there's no crash.
  - [ ] Corrupt `settings.toml` and start the tray: a `.bak` file exists, defaults are used, and one balloon appears.
  - [ ] Run for 24 hours with normal use: private working set ≤ 3 MB, measured as found (no trim right before), and CPU average 0.0%.

- [ ] **Step 3: Commit:** `feat: user-facing error notices`. Tag it `v1.0.0`.

---

### Task 8 (v2): Rainmeter layouts

**Files:**
- Modify: `src/switch.rs`, `src/menu.rs` (enable the Rainmeter row), `ui/panel.slint`, `src/panel.rs`

**Interfaces:**
- Produces:
  ```rust
  pub fn rainmeter_exe() -> Option<PathBuf>                    // registry HKLM\SOFTWARE\WOW6432Node\Rainmeter (default), else %ProgramFiles%\Rainmeter\Rainmeter.exe; must exist
  pub fn rainmeter_layouts(appdata: &Path) -> Vec<String>       // dir names in <appdata>\Rainmeter\Layouts, sorted
  pub fn load_layout(exe: &Path, name: &str) -> windows::core::Result<()>   // ShellExecuteW exe, `!LoadLayout "<name>"`
  ```

- [ ] **Step 1: Write the failing test `layouts_from_dir`.**
  - Create a temp dir with `Rainmeter\Layouts\DuskDark\` and `Rainmeter\Layouts\DuskLight\`, plus a stray file `x.txt`.
  - Expected result: `["DuskDark", "DuskLight"]`.

- [ ] **Step 2: Run `cargo test switch`.** Expected: FAIL.

- [ ] **Step 3: Implement.**
  - Hook `load_layout` into Apply (APP_FLOW §7), only when the theme actually changed.
  - Add the panel dropdowns. When Rainmeter is missing, the card is disabled with the note `Rainmeter not found`.

- [ ] **Step 4: Run the checks.**
  - `cargo test` → pass.
  - Manual: with two saved layouts, each switch swaps the skins.
  - Manual: with Rainmeter uninstalled (or `rainmeter_exe` returning `None`), switches still work.

- [ ] **Step 5: Commit:** `feat: switch Rainmeter layouts with theme`. Tag it `v2.0.0`.
