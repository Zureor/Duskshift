# Power rules and On the go Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Theme follows power (charging → light, On the go → dark, Energy Saver → dark, then schedule), plus an On the go toggle that forces Energy Saver, dark mode and 60 Hz and restores them when turned off.

**Architecture:**
- **Rule order:** a pure function in `schedule.rs` decides it, and is unit-tested.
- **Windows calls:** a new `power.rs` holds the Energy Saver threshold and the built-in screen's refresh rate.
- **The tray** owns all of it:
  - It registers two more power notifications on its existing window.
  - It keeps the live power inputs in `State`.
  - It applies On the go on and off in one function that runs from `reconcile`.
- **The panel and the `--restore-on-the-go` flag** only write `settings.toml`. The panel then asks the tray to reload, as today.

**Tech Stack:** Rust 2024, windows-rs 0.101, Slint 1.19, Inno Setup 6.

**Spec:** `docs/superpowers/specs/2026-12-21-power-rules-design.md`

## Global Constraints

- **Event-driven only:** no new timers, threads or polling. Idle RAM stays about 0.6 MB.
- **No admin rights:** every call works for a standard user.
- **Settings stay compatible:**
  - New settings fields are `#[serde(default)]`, so old files load unchanged.
  - All three toggles default to off or inactive.
- **Tray writes:** all go through `settings::edit` (read-modify-write).
- **Energy Saver status:** read from `GUID_ENERGY_SAVER_STATUS = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000)`, which isn't in windows-rs. A value above 0 means on.
  - Fallback: `GUID_POWER_SAVING_STATUS`, registered as well; whichever reports last wins.
  - Never `GetSystemPowerStatus`, which misreports on 24H2+.
- **Energy Saver threshold:**
  - Change only the DC value of `GUID_ENERGY_SAVER_SUBGROUP`/`GUID_ENERGY_SAVER_BATTERY_THRESHOLD`.
  - Call `PowerSetActiveScheme` on the same scheme after writing.
  - On restore, use the saved scheme GUID.
- **Refresh rate:**
  - Change only the built-in screen: the `QueryDisplayConfig` path with `outputTechnology` INTERNAL, DISPLAYPORT_EMBEDDED or UDI_EMBEDDED.
  - Keep its width, height and bits per pixel.
  - Target: the highest supported rate ≤ 60. If there is none, skip the step and show one balloon.
- **Copy:** "Light while charging", "Dark with Energy Saver", "On the go". Panel caption: "These override the schedule". On the go subtitle: "Energy Saver on, dark mode, 60 Hz. Turning it off restores your previous settings."
- **Commits:** end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Exit with On the go active:** the threshold and refresh rate are restored before the window is destroyed, and `settings.toml` shows `active = false` with no saved values.
2. **The panel saves while On the go is active:** `apply_form` keeps `on_the_go.saved` untouched. The panel only flips `active`, so the saved values survive.
3. **Turning On the go on twice, or startup with `active = true` and saved values present:** the app never overwrites `saved` with the already-forced values (100%, 60 Hz). Otherwise turning it off would restore the forced state. The snapshot is taken only when `saved` is `None`, and persisted before `force()`.
4. **Hotkey in Manual mode while a power rule is active:** the toggle holds until the next power input change. Before this change it was dropped.
5. **Plugging in with "Light while charging" off:** the AC change still clears a hotkey override (the spec says any power input change). The theme then falls to the next rule.

---

### Task 1: Settings fields

**Files:**
- Modify: `src/settings.rs`

**Interfaces:**
- Produces:
  - `pub struct Power { pub light_when_charging: bool, pub dark_with_energy_saver: bool }` (Default: both false).
  - `pub struct OnTheGo { pub active: bool, pub saved: Option<Saved> }`.
  - `pub struct Saved { pub scheme: String /* GUID as "xxxxxxxx-…" */, pub threshold: u32, pub refresh_hz: Option<u32> }`.
  - New `Settings` fields: `pub power: Power`, `pub on_the_go: OnTheGo`. All `#[serde(default)]`, `Clone, PartialEq, Debug, Serialize, Deserialize`.

- [ ] **Step 1: Write failing tests** in the existing `#[cfg(test)]` module:
  - `old_file_loads_with_power_off`: a TOML string without `[power]`/`[on_the_go]` parses into `power == Power::default()` and `on_the_go == OnTheGo::default()`, with `active == false` and `saved == None`.
  - `on_the_go_round_trips`: Settings with `on_the_go = OnTheGo { active: true, saved: Some(Saved { scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".into(), threshold: 30, refresh_hz: Some(119) }) }` goes through `save` and then `load`, and comes back equal.
- [ ] **Step 2: Run** `cargo test settings::` — Expected: compile FAIL (types missing).
- [ ] **Step 3: Add the structs and fields.**
- [ ] **Step 4: Run** `cargo test` — Expected: all pass.
- [ ] **Step 5: Commit** `feat: settings for power rules and On the go`

### Task 2: Rule order (pure)

**Files:**
- Modify: `src/schedule.rs`

**Interfaces:**
- Consumes: `settings::Power` (Task 1). To keep `schedule.rs` free of the settings module, pass plain bools.
- Produces:
  - `#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)] pub struct PowerInputs { pub on_ac: bool, pub energy_saver: bool, pub on_the_go: bool }`
  - `pub fn power_theme(light_when_charging: bool, dark_with_energy_saver: bool, p: PowerInputs) -> Option<Theme>`
    - Charging (if enabled) → Light.
    - Else On the go → Dark.
    - Else Energy Saver (if enabled) → Dark.
    - Else `None`.

- [ ] **Step 1: Write failing test** `power_rule_order`, asserting each row:
  - (true, true, {ac, saver, otg}) → Light
  - (false, true, {ac, saver, otg}) → Dark (On the go)
  - (true, true, {!ac, saver, !otg}) → Dark
  - (true, false, {!ac, saver, !otg}) → None
  - (false, false, {!ac, !saver, otg}) → Dark
  - (true, true, {!ac, !saver, !otg}) → None
- [ ] **Step 2: Run** `cargo test power_rule_order` — Expected: compile FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` — Expected: pass.
- [ ] **Step 5: Commit** `feat: power rule priority`

### Task 3: power.rs (Windows calls)

**Files:**
- Create: `src/power.rs`
- Modify: `src/main.rs` (`mod power;`), `Cargo.toml` (add the windows feature `Win32_Devices_Display`)

**Interfaces:**
- Consumes: `settings::Saved` (Task 1).
- Produces:
  - `pub const GUID_ENERGY_SAVER_STATUS: GUID`.
  - `pub fn pick_rate(rates: &[u32], target: u32) -> Option<u32>`: the highest rate ≤ target. Pure.
  - `pub fn snapshot() -> Saved`: changes nothing. Reads the active scheme GUID, its DC threshold, and the built-in screen's current rate (`None` if there's no built-in screen or no rate ≤ 60 to switch to).
  - `pub fn force(saved: &Saved) -> bool`: idempotent.
    - Sets the active scheme's DC threshold to 100 if it isn't already, and re-activates the scheme.
    - If `saved.refresh_hz` is `Some`, sets the built-in screen to `pick_rate(.., 60)` unless it's already there.
    - Returns `false` if the refresh step was wanted but failed.
  - `pub fn restore(saved: &Saved)`:
    - Writes `saved.threshold` to `saved.scheme`, and re-activates that scheme only if it is still the active one.
    - If `refresh_hz` is `Some`, sets that rate on the built-in screen.
- Notes:
  - Read modes with `EnumDisplaySettingsW(device, i)`, keeping modes with the same width, height and bits per pixel.
  - Map the internal path to its GDI name with `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME)`.
  - Apply with `ChangeDisplaySettingsExW(name, &devmode, None, CDS_UPDATEREGISTRY, None)`.

- [ ] **Step 1: Write failing tests:**
  - `pick_rate_takes_highest_at_or_under_target`:
    - `pick_rate(&[48, 59, 60, 119], 60) == Some(60)`
    - `pick_rate(&[59, 119], 60) == Some(59)`
    - `pick_rate(&[120, 144], 60) == None`
  - An `#[ignore]` manual test `engage_then_restore_round_trip`:
    1. Take `let s = snapshot()`.
    2. Call `force(&s)`, then assert `snapshot().threshold == 100`.
    3. Call `restore(&s)`, then assert `snapshot().threshold == s.threshold`.
- [ ] **Step 2: Run** `cargo test pick_rate` — Expected: compile FAIL.
- [ ] **Step 3: Implement** `power.rs`.
- [ ] **Step 4: Run** `cargo test` — Expected: pass.
- [ ] **Step 5: Run** `cargo test engage_then_restore -- --ignored` on the laptop, on AC — Expected: pass.
  - The screen visibly flips to about 60 Hz and back.
  - `powercfg /qh SCHEME_CURRENT SUB_ENERGYSAVER ESBATTTHRESHOLD` shows a DC value of `0x1e` afterwards.
- [ ] **Step 6: Commit** `feat: Energy Saver threshold and refresh rate control`

### Task 4: Tray wiring

**Files:**
- Modify: `src/tray.rs`

**Interfaces:**
- Consumes: Task 1 `Settings.power`/`on_the_go`, Task 2 `PowerInputs`/`power_theme`, Task 3 `power::*`.
- Produces:
  - `State.power: PowerInputs`.
  - `fn sync_on_the_go(st: &mut State, hwnd: HWND)`.
  - The `reconcile` behaviour below.
- Behaviour:
  - **Registration:** in `run()`, register `GUID_ACDC_POWER_SOURCE`, `power::GUID_ENERGY_SAVER_STATUS` and `GUID_POWER_SAVING_STATUS` next to the display GUID.
  - **`PBT_POWERSETTINGCHANGE`:**
    - Decode the DWORD at `Data`: AC means `v == 0`, Energy Saver means `v > 0`.
    - If the value differs from `st.power`, update it, set `st.override_ = None` and reconcile (via `run_or_requeue` with `WM_APP_RECONCILE`).
    - `on_the_go` in `PowerInputs` mirrors `settings.on_the_go.active`.
  - **`sync_on_the_go`**, called at the top of `reconcile`:
    - If `active && saved.is_none()`: take `power::snapshot()`, **store it with `settings::edit` first**, then call `power::force()`. Show one balloon if it returns `false`. Because the snapshot is saved before anything changes, a crash never leaves forced values without the originals on disk.
    - If `active && saved.is_some()` (startup, or reload): call `power::force()` again. It's idempotent: it re-applies only what drifted.
    - If `!active && saved.is_some()`: run `power::restore`, then clear `saved` with `settings::edit`.
    - If `active` changed since the last call: clear `override_`.
  - **`reconcile` theme:**
    - `desired = override_ or power_theme(...) or the schedule's desired_theme`.
    - With no schedule rules (Manual mode, or Sun without a location): apply the override or power theme if there is one. Otherwise keep today's `sync_wallpaper` path.
    - The timer is armed only when there are schedule rules, as today.
  - **`manual_toggle` and `external_change`:** set the override when schedule rules exist (until `next_switch`, as today), or when `power_theme(...)` is `Some` (until `Local::now() + 3650 days`, cleared by the next power change).
  - **`exit`:** take the state. If `on_the_go.active`, set `active = false` with `settings::edit` and call `sync_on_the_go`. Then do the existing icon removal and window destruction.
  - **`tooltip`:** when a power rule decides, show "Light — charging", "Dark — On the go" or "Dark — Energy Saver".

- [ ] **Step 1: Write a failing test.** Extract `fn pick(override_: Option<Theme>, power: Option<Theme>, schedule: Option<Theme>) -> Option<Theme>` as a pure function in `tray.rs` and add `pick_prefers_override_then_power_then_schedule`:
  - `(Some(L), Some(D), Some(D)) → Some(L)`
  - `(None, Some(D), Some(L)) → Some(D)`
  - `(None, None, Some(L)) → Some(L)`
  - `(None, None, None) → None`
- [ ] **Step 2: Run** `cargo test pick_prefers` — Expected: compile FAIL.
- [ ] **Step 3: Implement** the behaviour above.
- [ ] **Step 4: Run** `cargo test` and `cargo build --release` — Expected: pass, no warnings.
- [ ] **Step 5: Manual check** with the release build. Turn "Light while charging" on, then plug and unplug: the theme flips within about 1 s each time. Turn On the go on, then off: 60 Hz, then back to 119 Hz. Exit the tray while On the go is on: 119 Hz again, and `settings.toml` has `active = false`.
- [ ] **Step 6: Commit** `feat: tray follows power rules and runs On the go`

### Task 5: Tray menu rows

**Files:**
- Modify: `src/menu.rs`, `src/tray.rs` (`handle`, `model`)

**Interfaces:**
- Produces:
  - New `Cmd::OnTheGo` (id 9), `Cmd::LightCharging` (id 10) and `Cmd::DarkSaver` (id 11). These ids must stay below `LIGHT_BASE`.
  - `Model.on_the_go: bool`, `Model.light_charging: bool`, `Model.dark_saver: bool`.
- Rows:
  - "On the go" with a check, right after the toggle row.
  - "Light while charging" and "Dark with Energy Saver" with checks, after the mode rows.
  - Glyphs and separators: the builder's call, in the existing style.
- `handle` maps:
  - `OnTheGo` → `s.on_the_go.active = !s.on_the_go.active`
  - `LightCharging` → `s.power.light_when_charging = !...`
  - `DarkSaver` → `s.power.dark_with_energy_saver = !...`

- [ ] **Step 1: Write a failing test** extending the existing `Cmd` id round-trip test: the three new commands survive `Cmd::from_id(c.id())`.
- [ ] **Step 2: Run** `cargo test menu::` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` — Expected: pass. Open the menu and check the three rows' checkmarks follow clicks.
- [ ] **Step 5: Commit** `feat: power rows in tray menu`

### Task 6: Settings panel Power section

**Files:**
- Modify: `ui/panel.slint`, `src/panel.rs`

**Interfaces:**
- Produces:
  - Slint properties `in-out bool light-charging`, `dark-saver`, `on-the-go`.
  - `Form.light_charging`, `Form.dark_saver`, `Form.on_the_go: bool`.
  - `apply_form` sets `power.*` and `on_the_go.active`, and **never** touches `on_the_go.saved`.
- UI: a "Power" group, placed after the schedule cards, with the caption "These override the schedule", the two toggles, and the "On the go" toggle with the subtitle from Global Constraints.

- [ ] **Step 1: Write a failing test** `apply_form_keeps_on_the_go_saved`:
  - Base settings have `on_the_go.saved = Some(Saved { scheme: "x".into(), threshold: 30, refresh_hz: Some(119) })` and `active = true`.
  - The form has `on_the_go = false`, `light_charging = true`.
  - The result has `active == false`, `saved` unchanged and `power.light_when_charging == true`.
- [ ] **Step 2: Run** `cargo test apply_form_keeps` — Expected: compile FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` — Expected: pass. Open `duskshift.exe --settings` and toggle each switch: the tray reacts after each save.
- [ ] **Step 5: Commit** `feat: Power section in settings panel`

### Task 7: Restore flag and uninstaller

**Files:**
- Modify: `src/main.rs`, `installer/duskshift.iss`

**Interfaces:**
- Consumes: `power::restore`, `settings::edit`.
- Produces:
  - `duskshift.exe --restore-on-the-go`: loads the settings. If `on_the_go.saved` is `Some`, it calls `power::restore`, then sets `active = false` and `saved = None` with `settings::edit`. It then exits without starting the tray.
  - In `[UninstallRun]`, as the first entry: `Filename: "{app}\duskshift.exe"; Parameters: "--restore-on-the-go"; Flags: runhidden waituntilterminated; RunOnceId: "RestoreOnTheGo"`.

- [ ] **Step 1: Manual check.**
  1. Turn On the go on, then kill the tray with `taskkill /f`.
  2. Run `duskshift.exe --restore-on-the-go`.
  3. Expected: 119 Hz, a DC threshold of `0x1e`, and `settings.toml` with `active = false`.
- [ ] **Step 2: Commit** `feat: restore On the go on uninstall`

### Task 8: README

**Files:**
- Modify: `README.md`

- [ ] **Step 1: Add the features** to the Features list: "Light while charging", "Dark with Energy Saver" and "On the go (Energy Saver, dark, 60 Hz in one click; restores on exit)". Also add one line to Usage on the priority order.
- [ ] **Step 2: Commit** `docs: power rules in README`
