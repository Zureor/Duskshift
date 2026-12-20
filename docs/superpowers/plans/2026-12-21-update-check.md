# Update Check Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Check GitHub for a newer DuskShift at startup (toggle, default on) and from the tray menu, show a native dialog with Update now / Later / Skip this version, and keep every setting across updates.

**Architecture:** A new `src/update.rs` holds pure parsing and version logic plus the Win32 parts (WinHTTP fetch and download, TaskDialog, install detection). The tray spawns one short-lived thread per check, so the tray's message loop never blocks. Settings gain an `Updates` struct. The panel gets one Switch.

**Tech Stack:** Rust 2024, windows-rs 0.101 (adds `Win32_Networking_WinHttp`), serde_json (direct dependency; already in Cargo.lock), Slint 1.19, winresource manifest, Inno Setup 6.

**Spec:** `docs/superpowers/specs/2026-12-21-update-check-design.md`

**Branch:** `feat/update-check`, cut from `feat/power-rules` (the spec and the power-rules menu ids 9–11 live there).

## Global Constraints

- The API URL is `https://api.github.com/repos/Zureor/Duskshift/releases/latest`. Send the header `User-Agent: DuskShift/<CARGO_PKG_VERSION>` and nothing else about the user.
- The setup asset name is `DuskShift-Setup-<version>.exe`. The tag form is `v<major>.<minor>.<patch>`.
- The automatic check waits 60 s after tray start and is silent on every failure or no-update result.
- Run the installer with `/SILENT /SUPPRESSMSGBOXES /NORESTART`.
- The install check reads `InstallLocation` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6C2B1E0A-5D7F-4E2B-9A61-3F0D8C4B7E15}_is1`.
- Only the user's own settings file is written, and only through `settings::edit`.
- Code comments and docs use normal prose. Commits end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Keep each file's line endings as they are (most `src/*.rs` are LF, check with `git ls-files --eol`).

## Review Focus

1. A tag like `v2.10.0` against `2.9.0` must count as newer: compare numbers, not strings.
2. A release with no setup asset: installed copies treat it as "no update" (nothing to run), portable copies still get the download page.
3. The settings panel is open and the user clicks Skip: the panel's next save must not erase `updates.skipped`.
4. A second "Check for updates" click while a check runs, including during the 60 s startup wait, does nothing.
5. The download is cut off or comes back short: the partial file is deleted and never run.

---

### Task 1: Settings `Updates` and the 2.1.1 compatibility test

**Files:**
- Modify: `src/settings.rs` (struct + field + tests)
- Modify: `src/panel.rs` (`save_keeping_tray_state`, tests)

**Interfaces:**
- Produces: `settings::Updates { pub auto_check: bool, pub skipped: Option<String> }`, with `Default` giving `auto_check: true, skipped: None` (hand-written `impl Default`; `#[serde(default)]` on the struct), and `Settings.updates: Updates`.

- [ ] **Step 1: Write the failing tests** in `src/settings.rs`:
  - `loads_a_2_1_1_file`: build a TOML string from `git show v2.1.1:src/settings.rs` field names, with non-default values for every 2.1.1 field (mode, light_at, dark_at, start_with_windows, sun lat/lon/offsets, wallpaper enabled/light/dark, rainmeter, hotkey). Assert `load` returns `LoadNote::Ok`, each of those values intact, `updates.auto_check == true` and `updates.skipped == None`.
  - `updates_round_trip`: save `Updates { auto_check: false, skipped: Some("2.2.0".into()) }`, load, compare.
  
  In `src/panel.rs`:
  - `panel_save_keeps_the_skipped_version`: the file has `updates.skipped = Some("2.2.0")`. Save the panel's copy, which has `skipped: None` and `auto_check: false`. Assert the file now has `skipped == Some("2.2.0")` and `auto_check == false`.
- [ ] **Step 2:** Run `cargo test loads_a_2_1_1_file updates_round_trip panel_save_keeps` (one test filter per run). Expected: FAIL. The two `Updates` tests don't compile until the field exists, so the compile error is the RED for them.
- [ ] **Step 3: Implement.** Add the struct and field. In `save_keeping_tray_state`, take `file.updates.skipped` before overwriting and put it back after, next to `on_the_go.saved`. Update its doc comment.
- [ ] **Step 4:** Run `cargo test`. Expected: all pass. The only warning allowed is the one already in `switch.rs`.
- [ ] **Step 5: Commit** with the message `feat: update settings, and a test that 2.1.1 settings load intact`.

### Task 2: Pure update logic

**Files:**
- Create: `src/update.rs` (pure part only)
- Modify: `src/main.rs` (add `mod update;`), `Cargo.toml` (add `serde_json = "1"`)

**Interfaces:**
- Produces:
  - `pub struct Release { pub version: String, pub page: String, pub setup: Option<Asset> }`
  - `pub struct Asset { pub url: String, pub size: u64 }`
  - `pub fn parse_release(json: &str) -> Option<Release>` takes `tag_name` without its leading `v`, takes `html_url` as the page, and takes the asset named exactly `DuskShift-Setup-<version>.exe`.
  - `pub fn newer(remote: &str, local: &str) -> bool` compares numeric `major.minor.patch`. If either side doesn't parse, it returns `false`.
  - `pub enum Offer { None, Install(Release), Page(Release) }`
  - `pub fn offer(rel: Option<Release>, local: &str, skipped: Option<&str>, manual: bool, installed: bool) -> Offer` returns:
    - `None` when there's no release, the release isn't newer, or it's skipped and `manual` is false;
    - otherwise `Install` if `installed` and the release has a setup asset;
    - otherwise `Page` if not `installed`;
    - otherwise `None` (installed copy, no setup asset).

- [ ] **Step 1: Write the failing tests** in `update.rs`:
  - `newer_compares_numbers`: `newer("2.10.0","2.9.0")` is true; `newer("2.1.1","2.1.1")` is false; `newer("2.1.0","2.1.1")` is false; `newer("x","2.1.1")` is false; `newer("3.0","2.1.1")` is false.
  - `parse_release_picks_the_setup_asset`: a sample JSON with tag `v2.2.0`, html_url, and two assets (`duskshift.exe` and `DuskShift-Setup-2.2.0.exe` with size 1234) gives version `"2.2.0"`, that page, and the setup url with size 1234. JSON without assets gives `setup: None`. Bad JSON gives `None`.
  - `offer_rules`: covers skipped auto (None), skipped manual (Install), portable (Page), installed without asset (None), and not newer (None).
- [ ] **Step 2:** Run `cargo test update::`. Expected: FAIL (functions missing).
- [ ] **Step 3: Implement** with `serde_json::Value`: no derive structs, a few lines.
- [ ] **Step 4:** Run `cargo test`. Expected: all pass.
- [ ] **Step 5: Commit** with the message `feat: release parsing and update offer rules`.

### Task 3: Win32 side: fetch, download, install check, dialog

**Files:**
- Modify: `src/update.rs`, `Cargo.toml` (feature `Win32_Networking_WinHttp`), `build.rs` (manifest)

**Interfaces:**
- Consumes: Task 2's `Release`, `Offer`, `offer`, `parse_release`; `settings::edit`, `settings::default_path`.
- Produces: `pub fn check(manual: bool)`, a blocking routine run on its own thread. It loads the settings, fetches, computes the `Offer`, and shows a dialog if needed:
  - **Install:** "Update now" first.
  - **Page:** "Open download page" first.
  - **Manual with no offer:** "DuskShift is up to date (x.y.z)."
  - **Manual with a fetch error:** "Couldn't check for updates."
  - **Skip:** writes `updates.skipped` through `settings::edit(path, &loaded, |s| s.updates.skipped = Some(v))`.

- [ ] **Step 1: Embed the manifest.** In `build.rs`, call `.set_manifest(...)` with a manifest that has only the `Microsoft.Windows.Common-Controls` 6.0.0.0 dependency. Build, then start the tray and the panel from the build. Check that the menu, the balloon and the panel look as before.
- [ ] **Step 2: `fn get(url: &str) -> Option<Vec<u8>>` and `fn download(url, size, dest, progress: impl FnMut(u64)) -> bool`.**
  - Use WinHTTP: `WinHttpOpen` with the User-Agent and `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`, `WinHttpCrackUrl`, `WinHttpConnect`, `WinHttpOpenRequest` with `WINHTTP_FLAG_SECURE`, send, receive, then read in a loop.
  - Set timeouts with `WinHttpSetTimeouts`: 10 s for resolve, connect, send and receive.
  - WinHTTP follows GitHub's redirect to the download CDN on its own.
  - `download` writes to `dest`. It returns false and deletes `dest` if the final byte count differs from `size`, on any error, or when `progress` asks to cancel. Pick a cancel signal: a shared `AtomicBool`, or have the callback return `bool`.
- [ ] **Step 3: `fn installed() -> bool`.** Read `InstallLocation` from the key in Global Constraints. Compare it with `current_exe()`'s parent: case-insensitive, trailing `\` trimmed. A missing key means `false`.
- [ ] **Step 4: Dialog.** Use `TaskDialogIndirect` with custom buttons:
  - Ids: 100 Update now or Open download page, 101 Later, 102 Skip this version.
  - Footer link "See what's new": `TDF_ENABLE_HYPERLINKS`. The callback's `TDN_HYPERLINK_CLICKED` opens `page` with `ShellExecuteW`.
  - **Install path:** clicking 100 navigates the dialog (`TDM_NAVIGATE_PAGE`) to a progress page with a Cancel button. Alternatively, open a second TaskDialog with `TDF_SHOW_PROGRESS_BAR`.
  - The download runs on its own worker thread and posts `TDM_SET_PROGRESS_BAR_POS`. When it finishes, run `ShellExecuteW(setup, "/SILENT /SUPPRESSMSGBOXES /NORESTART")` and close the dialog.
  - On failure, show "Download failed." with the page link.
  - Save the setup file to `%TEMP%\DuskShift-Setup-<version>.exe`.
- [ ] **Step 5: Manual check of the real API.** Add an `#[ignore]` test, `fetches_latest_release`. It calls `get` on the API URL, runs `parse_release`, and asserts the version parses and `newer(&v, "0.0.1")`. Run it with `cargo test fetches_latest_release -- --ignored`. Expected: PASS (v2.1.1 is live).
- [ ] **Step 6:** Run `cargo test`. Expected: all pass.
- [ ] **Step 7: Commit** with the message `feat: update check over WinHTTP with a native dialog`.

### Task 4: Wire into tray, menu and panel

**Files:**
- Modify: `src/tray.rs`, `src/menu.rs`, `src/panel.rs`, `ui/panel.slint`

**Interfaces:**
- Consumes: `update::check(manual: bool)`, `settings::Updates`.
- Produces: `Cmd::CheckUpdates` with id 12; `Form.auto_update: bool`.

- [ ] **Step 1: Write the failing tests.**
  - In `menu.rs`, add `Cmd::CheckUpdates` to the existing id round-trip test list (line ~477).
  - In `panel.rs`, add `apply_form_sets_auto_check`: a form with `auto_update: false` gives `updates.auto_check == false` and keeps `base.updates.skipped`.
- [ ] **Step 2:** Run `cargo test`. Expected: FAIL (variant and field missing).
- [ ] **Step 3: Implement.**
  - `menu.rs`: add `Cmd::CheckUpdates` (12). Add the row "Check for updates" with glyph `0xE895` (Sync) just above Settings.
  - `tray.rs`: add `static CHECKING: AtomicBool`. Add `fn start_check(manual: bool, delay: Duration)`: if `CHECKING.swap(true)` was already true, return. Otherwise spawn a thread that sleeps `delay`, calls `update::check(manual)`, then clears the flag.
    - In `run`, after `reconcile`, when `st.settings.updates.auto_check`, call `start_check(false, 60s)`.
    - `handle` maps `Cmd::CheckUpdates` to `start_check(true, 0)`.
  - Panel: add a `Card` "Check for updates automatically" (glyph `\u{E895}`) after "Start with Windows", with a Switch bound to `auto-update`. Add `Form.auto_update`, load it from `s.updates.auto_check`, and have `apply_form` set it.
- [ ] **Step 4:** Run `cargo test`. Expected: all pass.
- [ ] **Step 5: Commit** with the message `feat: Check for updates in tray menu and settings`.

### Task 5: README and end-to-end check

**Files:**
- Modify: `README.md` (a features line and an "Updates" note). Keep the fork's uncommitted `docs/WHY.md` link out of the staged change.

- [ ] **Step 1: README.**
  - Add a line saying DuskShift checks for updates at start (it can be turned off in Settings) and from the tray menu.
  - Add a line saying the portable exe opens the download page instead of updating itself.
  - Add a line saying settings live in `%APPDATA%\DuskShift` and survive updates; if a file can't be read, it's kept as `settings.toml.bak`.
- [ ] **Step 2: End-to-end check.** To make an update appear, build a copy with `version = "2.0.0"` in a scratch copy of `Cargo.toml`, or temporarily lower `CARGO_PKG_VERSION` through an env override in the test build only. Then:
  1. Run it portable: the dialog offers "Open download page".
  2. Run it from the installed path: the dialog offers "Update now".
  3. Click Skip, then run a manual check: the dialog still appears.
  4. Use a normal 2.x build: a manual check says up to date.
  
  Don't click "Update now" against the real release without the user present.
- [ ] **Step 3: Commit** with the message `docs: update check in README`.
