//! settings.toml: load/save, defaults, hotkey parsing, autostart registry value.

use crate::schedule::Rules;
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Sun,
    #[default]
    Schedule,
    Manual,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    #[serde(with = "hhmm")]
    pub light_at: NaiveTime,
    #[serde(with = "hhmm")]
    pub dark_at: NaiveTime,
    pub start_with_windows: bool,
    pub sun: Sun,
    pub wallpaper: Wallpaper,
    pub rainmeter: Rainmeter,
    pub hotkey: Hotkey,
    pub power: Power,
    pub on_the_go: OnTheGo,
    pub updates: Updates,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Updates {
    /// Check GitHub for a newer release a minute after the tray starts.
    pub auto_check: bool,
    /// A version the user chose to skip; the automatic check stays quiet about it.
    pub skipped: Option<String>,
}

impl Default for Updates {
    fn default() -> Self {
        Self { auto_check: true, skipped: None }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Power {
    pub light_when_charging: bool,
    pub dark_with_energy_saver: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct OnTheGo {
    pub active: bool,
    /// What On the go changed, saved before changing it; `None` while off.
    pub saved: Option<Saved>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Saved {
    /// Power scheme GUID whose Energy Saver threshold was changed.
    pub scheme: String,
    /// Its DC Energy Saver threshold before (percent).
    pub threshold: u32,
    /// The built-in screen's refresh rate before; `None` if it wasn't changed.
    pub refresh_hz: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Sun {
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub sunrise_offset_min: i32,
    pub sunset_offset_min: i32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Wallpaper {
    pub enabled: bool,
    pub light: Option<PathBuf>,
    pub dark: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Rainmeter {
    pub enabled: bool,
    pub light_layout: String,
    pub dark_layout: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Hotkey {
    pub enabled: bool,
    pub combo: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::Schedule,
            light_at: NaiveTime::from_hms_opt(7, 0, 0).unwrap(),
            dark_at: NaiveTime::from_hms_opt(19, 0, 0).unwrap(),
            start_with_windows: false,
            sun: Sun::default(),
            wallpaper: Wallpaper::default(),
            rainmeter: Rainmeter::default(),
            hotkey: Hotkey::default(),
            power: Power::default(),
            on_the_go: OnTheGo::default(),
            updates: Updates::default(),
        }
    }
}
impl Default for Rainmeter {
    fn default() -> Self {
        Rainmeter { enabled: false, light_layout: "DuskLight".into(), dark_layout: "DuskDark".into() }
    }
}
impl Default for Hotkey {
    fn default() -> Self {
        Hotkey { enabled: false, combo: "Win+Shift+D".into() }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoadNote {
    Ok,
    Missing,
    BackedUp,
    /// Exists but couldn't be read (locked): don't save over it.
    Unreadable,
}

mod hhmm {
    use chrono::NaiveTime;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(t: &NaiveTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&t.format("%H:%M").to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveTime, D::Error> {
        let s = String::deserialize(d)?;
        NaiveTime::parse_from_str(&s, "%H:%M").map_err(serde::de::Error::custom)
    }
}

pub fn default_path() -> PathBuf {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    appdata.join("DuskShift").join("settings.toml")
}

/// Missing file -> defaults. Unparseable or non-UTF-8 file -> renamed to `settings.toml.bak`, defaults.
/// Any other read error (e.g. locked) -> defaults with `Unreadable`; callers must not save over it.
pub fn load(path: &Path) -> (Settings, LoadNote) {
    let parsed = match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map_err(|_| ()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Settings::default(), LoadNote::Missing),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(()),
        Err(_) => return (Settings::default(), LoadNote::Unreadable),
    };
    match parsed {
        Ok(s) => (s, LoadNote::Ok),
        Err(_) => {
            let _ = std::fs::rename(path, path.with_extension("toml.bak"));
            (Settings::default(), LoadNote::BackedUp)
        }
    }
}

/// Atomic: write a temp file next to it, then rename over the original.
pub fn save(path: &Path, s: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = toml::to_string(s).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Read-modify-write: applies `f` to the file as it is now (not to a possibly stale copy), saves,
/// and returns the result. `fallback` stands in for a missing or broken file. `None` (nothing
/// saved) if the file can't be read, so another process's edits are never overwritten.
pub fn edit(path: &Path, fallback: &Settings, f: impl FnOnce(&mut Settings)) -> Option<Settings> {
    let mut s = match load(path) {
        (_, LoadNote::Unreadable) => return None,
        (s, LoadNote::Ok) => s,
        _ => fallback.clone(),
    };
    f(&mut s);
    save(path, &s).ok()?;
    Some(s)
}

impl Settings {
    /// `None` for Manual mode, or Sun mode without a valid location.
    pub fn rules(&self) -> Option<Rules> {
        match self.mode {
            Mode::Manual => None,
            Mode::Schedule => Some(Rules::Schedule { light_at: self.light_at, dark_at: self.dark_at }),
            Mode::Sun => {
                let (lat, lon) = (self.sun.lat?, self.sun.lon?);
                if !((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)) {
                    return None;
                }
                Some(Rules::Sun {
                    lat,
                    lon,
                    sunrise_offset_min: self.sun.sunrise_offset_min.clamp(-120, 120),
                    sunset_offset_min: self.sun.sunset_offset_min.clamp(-120, 120),
                })
            }
        }
    }
}

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;
pub const MOD_NOREPEAT: u32 = 0x4000;

/// "Win+Shift+D" -> (MOD_* | MOD_NOREPEAT, virtual-key code). Needs Win, Ctrl or Alt.
pub fn parse_combo(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut vk) = (0, None);
    for part in s.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "WIN" => mods |= MOD_WIN,
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "ALT" => mods |= MOD_ALT,
            "SHIFT" => mods |= MOD_SHIFT,
            key if vk.is_none() => vk = Some(key_code(key)?),
            _ => return None, // two non-modifier keys
        }
    }
    let needs_one = MOD_WIN | MOD_CONTROL | MOD_ALT;
    (mods & needs_one != 0).then_some((mods | MOD_NOREPEAT, vk?))
}

/// A-Z, 0-9 and F1-F24.
fn key_code(key: &str) -> Option<u32> {
    let b = key.as_bytes();
    match b {
        [c] if c.is_ascii_uppercase() || c.is_ascii_digit() => Some(*c as u32),
        [b'F', rest @ ..] => {
            let n: u32 = std::str::from_utf8(rest).ok()?.parse().ok()?;
            (1..=24).contains(&n).then_some(0x70 + n - 1)
        }
        _ => None,
    }
}

/// Write or remove `HKCU\...\Run\DuskShift` pointing at this exe.
pub fn set_autostart(on: bool) -> windows::core::Result<()> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    use windows::core::{HSTRING, w};
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    unsafe {
        if on {
            let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_thread())?;
            let value: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER, key, w!("DuskShift"), REG_SZ.0,
                Some(value.as_ptr().cast()), (value.len() * 2) as u32,
            ).ok()
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, &HSTRING::from("DuskShift"));
            if r.0 == 2 { Ok(()) } else { r.ok() } // ERROR_FILE_NOT_FOUND: already off
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_utf8_backs_up() {
        let p = tmp("utf8");
        std::fs::write(&p, b"mode = \"sun\"\n# caf\xE9\n").unwrap();
        assert_eq!(load(&p).1, LoadNote::BackedUp);
        assert!(p.with_extension("toml.bak").exists());
    }

    #[test]
    fn locked_file_is_unreadable_not_missing() {
        use std::os::windows::fs::OpenOptionsExt;
        let p = tmp("locked");
        std::fs::write(&p, "mode = \"manual\"\n").unwrap();
        let _lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        assert_eq!(load(&p).1, LoadNote::Unreadable);
        assert!(!p.with_extension("toml.bak").exists(), "a locked file is not touched");
    }

    #[test]
    fn edit_keeps_what_another_process_saved() {
        let p = tmp("edit");
        let mut on_disk = Settings::default();
        on_disk.wallpaper.light = Some("C:\\day.jpg".into()); // saved by the panel
        save(&p, &on_disk).unwrap();
        let stale = Settings::default(); // tray's copy, missed the reload
        let s = edit(&p, &stale, |s| s.wallpaper.enabled = true).unwrap();
        assert!(s.wallpaper.enabled);
        assert_eq!(s.wallpaper.light, Some("C:\\day.jpg".into()), "panel's edit survives");
        assert_eq!(load(&p).0, s, "and is what's on disk");
    }

    #[test]
    fn edit_never_saves_over_a_locked_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let p = tmp("edit-locked");
        std::fs::write(&p, "mode = \"manual\"\n").unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        assert!(edit(&p, &Settings::default(), |s| s.wallpaper.enabled = true).is_none());
        drop(lock);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "mode = \"manual\"\n");
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("duskshift-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("settings.toml")
    }

    #[test]
    fn defaults_match_prd() {
        let s = Settings::default();
        assert_eq!(s.mode, Mode::Schedule);
        assert_eq!(s.light_at, NaiveTime::from_hms_opt(7, 0, 0).unwrap());
        assert_eq!(s.dark_at, NaiveTime::from_hms_opt(19, 0, 0).unwrap());
        assert!(!s.start_with_windows && !s.wallpaper.enabled && !s.rainmeter.enabled && !s.hotkey.enabled);
        assert_eq!(s.hotkey.combo, "Win+Shift+D");
        assert_eq!((s.rainmeter.light_layout.as_str(), s.rainmeter.dark_layout.as_str()), ("DuskLight", "DuskDark"));
        assert_eq!((s.sun.sunrise_offset_min, s.sun.sunset_offset_min), (0, 0));
    }

    #[test]
    fn loads_a_2_1_1_file() {
        // Every field 2.1.1 wrote, with non-default values, as 2.1.1 saved them.
        let p = tmp("v211");
        std::fs::write(&p, r#"mode = "sun"
light_at = "06:30"
dark_at = "20:15"
start_with_windows = true

[sun]
lat = 23.8
lon = 90.4
sunrise_offset_min = 10
sunset_offset_min = -20

[wallpaper]
enabled = true
light = 'C:\day.jpg'
dark = 'C:\night.jpg'

[rainmeter]
enabled = true
light_layout = "Day"
dark_layout = "Night"

[hotkey]
enabled = true
combo = "Ctrl+Alt+T"
"#).unwrap();
        let (s, note) = load(&p);
        assert_eq!(note, LoadNote::Ok);
        assert_eq!(s.mode, Mode::Sun);
        assert_eq!((s.light_at, s.dark_at), (NaiveTime::from_hms_opt(6, 30, 0).unwrap(), NaiveTime::from_hms_opt(20, 15, 0).unwrap()));
        assert!(s.start_with_windows);
        assert_eq!((s.sun.lat, s.sun.lon, s.sun.sunrise_offset_min, s.sun.sunset_offset_min), (Some(23.8), Some(90.4), 10, -20));
        assert!(s.wallpaper.enabled);
        assert_eq!((s.wallpaper.light, s.wallpaper.dark), (Some("C:\\day.jpg".into()), Some("C:\\night.jpg".into())));
        assert!(s.rainmeter.enabled);
        assert_eq!((s.rainmeter.light_layout.as_str(), s.rainmeter.dark_layout.as_str()), ("Day", "Night"));
        assert!(s.hotkey.enabled);
        assert_eq!(s.hotkey.combo, "Ctrl+Alt+T");
        assert!(s.updates.auto_check, "update check defaults to on");
        assert_eq!(s.updates.skipped, None);
    }

    #[test]
    fn updates_round_trip() {
        let p = tmp("updates");
        let mut s = Settings::default();
        s.updates = Updates { auto_check: false, skipped: Some("2.2.0".into()) };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), (s, LoadNote::Ok));
    }

    #[test]
    fn defaults_roundtrip() {
        let p = tmp("roundtrip");
        save(&p, &Settings::default()).unwrap();
        assert_eq!(load(&p), (Settings::default(), LoadNote::Ok));
        assert!(std::fs::read_to_string(&p).unwrap().contains("light_at = \"07:00\""));
    }

    #[test]
    fn old_file_loads_with_power_off() {
        let p = tmp("oldpower");
        std::fs::write(&p, "mode = \"schedule\"\nlight_at = \"05:00\"\n").unwrap();
        let (s, _) = load(&p);
        assert_eq!(s.power, Power::default());
        assert!(!s.power.light_when_charging && !s.power.dark_with_energy_saver);
        assert_eq!(s.on_the_go, OnTheGo::default());
        assert!(!s.on_the_go.active && s.on_the_go.saved.is_none());
    }

    #[test]
    fn on_the_go_round_trips() {
        let p = tmp("otg");
        let saved = Saved { scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".into(), threshold: 30, refresh_hz: Some(119) };
        let s = Settings { on_the_go: OnTheGo { active: true, saved: Some(saved) }, ..Settings::default() };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), (s, LoadNote::Ok));
    }

    #[test]
    fn missing_file_gives_defaults() {
        let p = tmp("missing");
        assert_eq!(load(&p), (Settings::default(), LoadNote::Missing));
    }

    #[test]
    fn missing_keys_take_defaults() {
        let p = tmp("partial");
        std::fs::write(&p, "mode = \"sun\"\n").unwrap();
        let (s, note) = load(&p);
        assert_eq!(note, LoadNote::Ok);
        assert_eq!(s, Settings { mode: Mode::Sun, ..Settings::default() });
    }

    #[test]
    fn broken_time_backs_up_and_defaults() {
        let p = tmp("broken");
        let bad = "dark_at = \"25:00\"\n";
        std::fs::write(&p, bad).unwrap();
        assert_eq!(load(&p), (Settings::default(), LoadNote::BackedUp));
        assert_eq!(std::fs::read_to_string(p.with_extension("toml.bak")).unwrap(), bad);
    }

    #[test]
    fn out_of_range_lat_means_no_location() {
        let mut s = Settings { mode: Mode::Sun, ..Settings::default() };
        s.sun.lat = Some(200.0);
        s.sun.lon = Some(10.0);
        assert_eq!(s.rules(), None);
        s.sun.lat = Some(23.81);
        s.sun.lon = Some(90.41);
        assert!(matches!(s.rules(), Some(Rules::Sun { .. })));
        s.sun.lon = None;
        assert_eq!(s.rules(), None);
    }

    #[test]
    fn manual_has_no_rules() {
        let s = Settings { mode: Mode::Manual, ..Settings::default() };
        assert_eq!(s.rules(), None);
        assert!(matches!(Settings::default().rules(), Some(Rules::Schedule { .. })));
    }

    #[test]
    fn parse_combo_cases() {
        assert_eq!(parse_combo("Win+Shift+D"), Some((MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, 0x44)));
        assert_eq!(parse_combo("Ctrl+Alt+F12"), Some((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x7B)));
        assert_eq!(parse_combo("Alt+7"), Some((MOD_ALT | MOD_NOREPEAT, 0x37)));
        assert_eq!(parse_combo("D"), None);
        assert_eq!(parse_combo("Shift+D"), None);
        assert_eq!(parse_combo(""), None);
        assert_eq!(parse_combo("Win+Shift"), None);
    }
}
