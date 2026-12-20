# Power rules and On the go: design

Date: 2026-12-21. Status: draft, awaiting approval.

## Intent

The owner runs DuskShift on a laptop and wants the theme to follow power, not just the clock, to save battery:

- **Light while charging** (toggle).
- **Dark with Energy Saver** (toggle).
- **On the go** (toggle): one switch for "I'm leaving the desk". It turns Energy Saver on, goes dark, and drops the laptop screen to 60 Hz. Turning it off puts Energy Saver and the refresh rate back the way they were. It restores them; it does not flip each one.

These rules override the light/dark schedule.

## Goals

- The theme follows this priority, highest first:
  1. **Charging** (if "Light while charging" is on): light.
  2. **On the go** (if active): dark.
  3. **Energy Saver** (if "Dark with Energy Saver" is on and Energy Saver is on): dark.
  4. **Schedule**: the current mode (custom times or sunset to sunrise).
- Event-driven, no polling. Idle RAM and CPU stay where they are today (about 0.6 MB, no wakeups).
- On the go survives a restart or a crash: the values it saved are on disk.

## Non-goals

- No hotkey for On the go. The tray menu and the settings panel are enough.
- No brightness, CPU or other power tweaks beyond the three On the go steps.
- No change to external monitors.

## Anti-goals

- Updating must not change anyone's behaviour. Both power toggles are off by default, and On the go starts inactive.
- On the go must never leave the machine stuck at 60 Hz or in Energy Saver because of a crash.
- Nothing needs admin rights. DuskShift installs per-user.

## Behaviour

- **Charging** means plugged in (AC), including at 100%.
- **When a power rule ends** (unplug, Energy Saver off, On the go off), the theme falls back to the next rule down, and finally to the schedule for the current moment.
- **Manual only mode**: the power rules still apply. Manual only turns off time-based switching, not power rules. When no power rule applies, the theme stays wherever it is, as today.
- **Hotkey and tray toggle**: these still flip the theme at any moment, as the existing override. The override now also clears on any change of the power inputs: plug, unplug, Energy Saver on or off, On the go on or off. It also clears at the next scheduled switch, as today.
- **Turning On the go on**:
  - Save the current Energy Saver battery threshold (the DC value of `ESBATTTHRESHOLD` on the active scheme), the active scheme GUID, and the built-in screen's current refresh rate.
  - Set the threshold to 100. Windows then runs Energy Saver whenever the laptop is on battery.
  - Set the built-in screen to 60 Hz, at the same resolution.
  - Theme: dark, through the priority list. Charging still wins and makes it light.
- **Turning On the go off**: write the saved threshold back to the saved scheme, set the saved refresh rate, clear the saved values, and reconcile the theme.
  - The theme itself is not saved; the rules decide it. If time passed, the schedule may give a different theme from the one before. The owner accepted this.
- **Plugging in while On the go is on**: the theme goes light, because charging wins. The threshold and 60 Hz stay, because On the go is still on.

## Verified facts (spike on the owner's laptop, Windows 11 build 26300)

- `powercfg /setdcvalueindex SCHEME_CURRENT SUB_ENERGYSAVER ESBATTTHRESHOLD 100` followed by `/setactive SCHEME_CURRENT` works without admin rights.
- On battery, Energy Saver then came on within seconds (at 99–100% charge).
- **Detecting Energy Saver:** `GetSystemPowerStatus().SystemStatusFlag` and WinRT `PowerManager.EnergySaverStatus` both reported **off** while Energy Saver was on. The only reliable source is `RegisterPowerSettingNotification` with `GUID_ENERGY_SAVER_STATUS` (`550E8400-E29B-41D4-A716-446655440000`). Its DWORD is 0 for off, 1 for standard and 2 for high savings; treat anything above 0 as on. Windows sends the current value immediately on registration.
- The owner's original threshold was 30% (DC) and 0 (AC). It was restored after the test.

## Approaches

1. **Power notifications in the tray (chosen).** Register `GUID_ACDC_POWER_SOURCE` and `GUID_ENERGY_SAVER_STATUS` on the existing tray window, next to the existing `GUID_CONSOLE_DISPLAY_STATE`. Both deliver their current value on registration and then on every change. This needs no thread, no timer and no polling.
2. **Polling `GetSystemPowerStatus` on a timer.** Rejected. It wakes the CPU for nothing, which works against the goal, and it misreports Energy Saver on this build.
3. **Task Scheduler power conditions.** Rejected. These only exist for "start on AC" and can't see Energy Saver, and they would add a second moving part outside the app.

For changing Energy Saver: use the power API in-process (`PowerReadDCValueIndex`, `PowerWriteDCValueIndex` and `PowerSetActiveScheme` on the `SUB_ENERGYSAVER`/`ESBATTTHRESHOLD` GUIDs), not a spawned `powercfg`. It behaves the same and needs no child process.

For the refresh rate: use `EnumDisplaySettingsW`/`ChangeDisplaySettingsExW` with `CDS_UPDATEREGISTRY` on the built-in screen. Find that screen with `QueryDisplayConfig`: the path whose `outputTechnology` is `DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL` (or `_DISPLAYPORT_EMBEDDED`/`_UDI_EMBEDDED`), mapped to its GDI device name. Change only the frequency and keep the current width, height and bit depth.

## Settings shape

New fields, all `#[serde(default)]` so existing files load unchanged:

```toml
[power]
light_when_charging = false
dark_with_energy_saver = false

[on_the_go]          # absent or active = false when off
active = false
scheme = "381b4222-…"  # saved when turned on
threshold = 30         # saved DC ESBATTTHRESHOLD
refresh_hz = 120       # saved refresh rate of the built-in screen
```

Writes go through `settings::edit` (read-modify-write), like every tray change.

## UI

- **Tray menu**: an "On the go" row with a checkmark, near the top under the toggle row, plus "Light while charging" and "Dark with Energy Saver" with checkmarks, grouped under the mode rows. Exact placement is the builder's call within the existing menu style.
- **Settings panel**: a "Power" section with the two toggles, captioned "These override the schedule", plus an "On the go" toggle with a one-line description: "Energy Saver on, dark mode, 60 Hz. Turning it off restores your previous settings."
- **Tray tooltip and icon**: no new icon. The tooltip may name the rule in charge (for example "Light — charging"). That's the builder's call.

## Edge cases

- **No battery (desktop):** the charging rule is always true if enabled. That's harmless, and the toggle can be hidden when no battery is present (builder's call).
- **Windows "Dynamic refresh rate":** out of scope. The owner's screen uses a fixed rate (119 Hz, modes 59–119). If Dynamic were on, forcing 60 Hz would turn it off and restoring would give a fixed rate, not Dynamic. Accepted as a known limit.
- **The built-in screen can't do 60 Hz:** pick the closest mode at or under 60 Hz (the owner's panel reports 59), If there is none, skip the refresh step, save nothing for it, and show one balloon.
- **No built-in screen** (lid closed, external only): skip the refresh step.
- **The user changes the threshold or refresh rate by hand while On the go is on:** turning it off still restores the saved values. Accepted: On the go owns these while it's on.
- **The active scheme changed while On the go is on:** restore the threshold on the saved scheme GUID, not the current one.
- **Exit from the tray while On the go is on:** turn On the go off first (restore threshold and refresh rate), then exit. *(Builder-check finding; designer's call.)*
- **Uninstall while On the go is on:** the uninstaller runs `duskshift.exe --restore-on-the-go` before `taskkill`. The new flag restores from `settings.toml` and exits; with nothing saved it does nothing. *(Designer's call.)*
- **Startup with `on_the_go.active = true`:** keep On the go on. Re-apply the threshold and 60 Hz only if they drifted.
- **The Energy Saver notification is missing (Windows before 24H2):** fall back to `GUID_POWER_SAVING_STATUS` (battery saver), which has the same meaning.

## Left to the builder

- Module layout. A small `power.rs` for the Windows calls is suggested; the rule ordering is a pure function next to `schedule::desired_theme` so it can be unit-tested.
- Exact menu row order and glyphs.
- Tooltip wording.
