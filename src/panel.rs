//! Settings panel process (`duskshift.exe --settings`): Slint UI, exits when closed.

use crate::schedule::{self, SunDay};
use crate::settings::{self, Mode, Settings};
use crate::switch;
use crate::tray::{CLASS, WM_APP_GET_STATE, WM_APP_RELOAD, WM_APP_TOGGLE, unpack_state};
use chrono::{Local, NaiveTime};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

slint::include_modules!();

/// What the form holds, as typed.
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub mode: i32,
    pub light_at: String,
    pub dark_at: String,
    pub lat: String,
    pub lon: String,
    pub sunrise_off: i32,
    pub sunset_off: i32,
    pub wallpaper_on: bool,
    pub hotkey_on: bool,
    pub autostart: bool,
    pub rainmeter_on: bool,
    pub light_layout: String,
    pub dark_layout: String,
    pub light_charging: bool,
    pub dark_saver: bool,
    pub on_the_go: bool,
    pub auto_update: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct FormErrors {
    pub time: String,
    pub location: String,
}

pub const TIME_ERROR: &str = "Enter times as HH:MM, for example 07:30.";
pub const LOCATION_ERROR: &str = "Latitude must be between -90 and 90, longitude between -180 and 180.";
pub const LOCATE_FAILED: &str =
    "Couldn't get your location. Turn on location in Windows Settings or type coordinates.";
pub const LOCKED: &str = "Settings file is in use by another app. Close it, then reopen settings.";
pub const HOTKEY_TAKEN: &str = "That shortcut is taken by another app.";
pub const HOTKEY_INVALID: &str = "Use Win, Ctrl or Alt with a letter, number or F-key.";

/// Applies the form onto `base`. Fields the form doesn't show (wallpaper paths, combo) stay as they are.
pub fn apply_form(form: &Form, base: &Settings) -> Result<Settings, FormErrors> {
    let mut s = base.clone();
    let mut e = FormErrors::default();
    s.mode = [Mode::Sun, Mode::Schedule, Mode::Manual][form.mode.clamp(0, 2) as usize];
    let time = |t: &str| NaiveTime::parse_from_str(t.trim(), "%H:%M").ok();
    // Only the shown card's fields can block a save; an invalid hidden field keeps its saved value.
    match (time(&form.light_at), time(&form.dark_at)) {
        (Some(l), Some(d)) => (s.light_at, s.dark_at) = (l, d),
        _ if s.mode == Mode::Schedule => e.time = TIME_ERROR.into(),
        _ => {}
    }
    let coord = |t: &str, max: f64| -> Result<Option<f64>, ()> {
        let t = t.trim();
        if t.is_empty() {
            return Ok(None);
        }
        t.parse::<f64>().ok().filter(|v| v.abs() <= max).map(Some).ok_or(())
    };
    match (coord(&form.lat, 90.0), coord(&form.lon, 180.0)) {
        (Ok(lat), Ok(lon)) => (s.sun.lat, s.sun.lon) = (lat, lon),
        _ if s.mode == Mode::Sun => e.location = LOCATION_ERROR.into(),
        _ => {}
    }
    s.sun.sunrise_offset_min = form.sunrise_off.clamp(-120, 120);
    s.sun.sunset_offset_min = form.sunset_off.clamp(-120, 120);
    s.wallpaper.enabled = form.wallpaper_on;
    s.hotkey.enabled = form.hotkey_on;
    s.start_with_windows = form.autostart;
    s.rainmeter.enabled = form.rainmeter_on;
    s.rainmeter.light_layout = form.light_layout.clone();
    s.rainmeter.dark_layout = form.dark_layout.clone();
    s.power.light_when_charging = form.light_charging;
    s.power.dark_with_energy_saver = form.dark_saver;
    s.on_the_go.active = form.on_the_go; // `saved` belongs to the tray
    s.updates.auto_check = form.auto_update; // `skipped` belongs to the update dialog
    if e == FormErrors::default() { Ok(s) } else { Err(e) }
}

/// Saves the panel's settings, except what only the tray writes: the values On the go saved before
/// changing Windows, and the version the update dialog was told to skip. Our copy may predate
/// them; losing the first would make On the go "restore" its own forced 60 Hz and Energy Saver.
pub fn save_keeping_tray_state(path: &std::path::Path, mine: &Settings) -> Option<Settings> {
    settings::edit(path, mine, |file| {
        let saved = file.on_the_go.saved.take();
        let skipped = file.updates.skipped.take();
        *file = mine.clone();
        file.on_the_go.saved = saved;
        file.updates.skipped = skipped;
    })
}

#[derive(Debug, PartialEq)]
pub enum KeyCapture {
    /// A modifier on its own: keep waiting.
    Ignore,
    Combo(String),
    Invalid,
}

/// Turns a Slint key event into a combo string like "Win+Shift+D".
pub fn capture_combo(text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> KeyCapture {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return KeyCapture::Invalid };
    let key = match c as u32 {
        0x10..=0x1A => return KeyCapture::Ignore, // Slint's modifier keys
        0xF704..=0xF71B => format!("F{}", c as u32 - 0xF703),
        _ if c.is_ascii_alphanumeric() => c.to_ascii_uppercase().to_string(),
        _ => return KeyCapture::Invalid,
    };
    let mods = [(meta, "Win"), (ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift")];
    let combo: Vec<&str> = mods.iter().filter(|m| m.0).map(|m| m.1).chain([key.as_str()]).collect();
    let combo = combo.join("+");
    if settings::parse_combo(&combo).is_some() { KeyCapture::Combo(combo) } else { KeyCapture::Invalid }
}

/// "Dark until 07:00" / "Light (manual)" from the tray's packed state.
pub fn status_line(dark: bool, next_min: Option<u16>) -> String {
    let theme = if dark { "Dark" } else { "Light" };
    match next_min {
        Some(m) => format!("{theme} until {:02}:{:02}", m / 60, m % 60),
        None => format!("{theme} (manual)"),
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn run() {
    unsafe {
        let _ = CreateMutexW(None, false, w!("Local\\DuskShift.Settings"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(None, w!("DuskShift settings")) {
                let _ = SetForegroundWindow(h);
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // file dialog and thumbnails
    }
    // Start off-screen: the window is moved next to the tray once its size is known.
    let _ = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|a| {
            use winit::platform::windows::WindowAttributesExtWindows;
            a.with_skip_taskbar(true).with_position(winit::dpi::PhysicalPosition::new(-32000, -32000))
        })
        .select();
    let Ok(ui) = Panel::new() else { return };
    let path = settings::default_path();
    let (loaded, note) = settings::load(&path);
    let readonly = note == settings::LoadNote::Unreadable;
    let st = Rc::new(RefCell::new(loaded));
    fill(&ui, &st.borrow());
    refresh_status(&ui);
    if readonly {
        ui.set_status(LOCKED.into());
    }

    let commit = {
        let (weak, st, path) = (ui.as_weak(), st.clone(), path.clone());
        Rc::new(move || {
            let Some(ui) = weak.upgrade() else { return };
            let s = st.borrow();
            if readonly {
                ui.set_status(LOCKED.into()); // never save defaults over a file we couldn't read
                return;
            }
            let _ = save_keeping_tray_state(&path, &s);
            if send(WM_APP_RELOAD).is_none() {
                let _ = settings::set_autostart(s.start_with_windows); // no tray to do it
            }
            ui.set_sun_line(sun_line(&s).into());
            refresh_status(&ui);
        })
    };

    ui.on_changed({
        let (weak, st, commit) = (ui.as_weak(), st.clone(), commit.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let result = apply_form(&form(&ui), &st.borrow());
            match result {
                Ok(new) => {
                    ui.set_time_error("".into());
                    ui.set_location_error("".into());
                    *st.borrow_mut() = new;
                    commit();
                }
                Err(e) => {
                    ui.set_time_error(e.time.into());
                    ui.set_location_error(e.location.into());
                }
            }
        }
    });
    ui.on_switch_now({
        let weak = ui.as_weak();
        move || {
            send(WM_APP_TOGGLE);
            if let Some(ui) = weak.upgrade() {
                refresh_status(&ui);
            }
        }
    });
    ui.on_detect({
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_detecting(true);
            ui.set_location_error("".into());
            let weak = ui.as_weak();
            std::thread::spawn(move || {
                let found = locate();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_detecting(false);
                    match found {
                        Some((lat, lon)) => {
                            ui.set_lat(format!("{lat:.2}").into());
                            ui.set_lon(format!("{lon:.2}").into());
                            ui.invoke_changed();
                        }
                        None => ui.set_location_error(LOCATE_FAILED.into()),
                    }
                });
            });
        }
    });
    ui.on_browse({
        let (weak, st, commit) = (ui.as_weak(), st.clone(), commit.clone());
        move |dark| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(file) = pick_image(hwnd(&ui)) else { return };
            {
                let mut s = st.borrow_mut();
                *if dark { &mut s.wallpaper.dark } else { &mut s.wallpaper.light } = Some(file);
            }
            fill_thumbs(&ui, &st.borrow());
            commit();
        }
    });
    ui.on_key({
        let (weak, st, commit) = (ui.as_weak(), st.clone(), commit.clone());
        move |text, ctrl, alt, shift, meta| {
            let Some(ui) = weak.upgrade() else { return };
            match capture_combo(&text, ctrl, alt, shift, meta) {
                KeyCapture::Ignore => {}
                KeyCapture::Invalid => ui.set_hotkey_error(HOTKEY_INVALID.into()),
                KeyCapture::Combo(combo) => {
                    ui.set_capturing(false);
                    ui.set_hotkey(combo.as_str().into());
                    ui.set_hotkey_on(true);
                    {
                        let mut s = st.borrow_mut();
                        s.hotkey.combo = combo;
                        s.hotkey.enabled = true;
                    }
                    commit();
                }
            }
        }
    });
    ui.on_open_file(move || {
        let _ = std::process::Command::new("notepad.exe").arg(&path).spawn();
    });
    ui.on_close_panel(|| {
        let _ = slint::quit_event_loop();
    });

    // Close on focus loss, unless a dialog of ours took focus or detection/capture is running.
    ui.window().on_winit_window_event({
        let weak = ui.as_weak();
        move |_, ev| {
            if let winit::event::WindowEvent::Focused(false) = ev {
                let weak = weak.clone();
                slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
                    if let Some(ui) = weak.upgrade()
                        && !ui.get_detecting()
                        && !ui.get_capturing()
                        && !foreground_is_ours()
                    {
                        let _ = slint::quit_event_loop();
                    }
                });
            }
            EventResult::Propagate
        }
    });

    if ui.show().is_err() {
        return;
    }
    place_when_ready(ui.as_weak());
    let _ = slint::run_event_loop_until_quit();
}

fn tray() -> Option<HWND> {
    unsafe { FindWindowW(CLASS, None).ok() }
}

/// Sends to the tray and waits (1 s max), so the status read after it is current.
fn send(msg: u32) -> Option<isize> {
    let h = tray()?;
    let mut out = 0usize;
    let ok = unsafe { SendMessageTimeoutW(h, msg, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, Some(&mut out)) };
    (ok.0 != 0).then_some(out as isize)
}

fn refresh_status(ui: &Panel) {
    match send(WM_APP_GET_STATE) {
        Some(v) => {
            let (dark, _, hotkey_failed, next) = unpack_state(v);
            ui.set_tray_running(true);
            ui.set_tray_dark(dark);
            ui.set_status(status_line(dark, next).into());
            let taken = hotkey_failed && ui.get_hotkey_on();
            ui.set_hotkey_error(if taken { HOTKEY_TAKEN } else { "" }.into());
        }
        None => {
            ui.set_tray_running(false);
            ui.set_status("DuskShift isn't running".into());
        }
    }
}

fn fill(ui: &Panel, s: &Settings) {
    let opt = |v: Option<f64>| v.map(|v| v.to_string()).unwrap_or_default();
    ui.set_mode(match s.mode {
        Mode::Sun => 0,
        Mode::Schedule => 1,
        Mode::Manual => 2,
    });
    ui.set_light_at(s.light_at.format("%H:%M").to_string().into());
    ui.set_dark_at(s.dark_at.format("%H:%M").to_string().into());
    ui.set_lat(opt(s.sun.lat).into());
    ui.set_lon(opt(s.sun.lon).into());
    ui.set_sunrise_off(s.sun.sunrise_offset_min);
    ui.set_sunset_off(s.sun.sunset_offset_min);
    ui.set_sun_line(sun_line(s).into());
    ui.set_wallpaper_on(s.wallpaper.enabled);
    ui.set_hotkey_on(s.hotkey.enabled);
    ui.set_hotkey(s.hotkey.combo.as_str().into());
    ui.set_autostart(s.start_with_windows);
    ui.set_version(VERSION.into());
    ui.set_rainmeter_found(switch::rainmeter_exe().is_some());
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    let layouts: Vec<slint::SharedString> = switch::rainmeter_layouts(&appdata).into_iter().map(Into::into).collect();
    ui.set_layouts(Rc::new(slint::VecModel::from(layouts)).into());
    ui.set_rainmeter_on(s.rainmeter.enabled);
    ui.set_light_layout(s.rainmeter.light_layout.as_str().into());
    ui.set_dark_layout(s.rainmeter.dark_layout.as_str().into());
    ui.set_light_charging(s.power.light_when_charging);
    ui.set_dark_saver(s.power.dark_with_energy_saver);
    ui.set_on_the_go(s.on_the_go.active);
    ui.set_auto_update(s.updates.auto_check);
    fill_thumbs(ui, s);
}

fn fill_thumbs(ui: &Panel, s: &Settings) {
    let name = |p: &Option<PathBuf>| {
        p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let img = |p: &Option<PathBuf>| p.as_deref().and_then(thumb).unwrap_or_default();
    ui.set_light_name(name(&s.wallpaper.light).into());
    ui.set_dark_name(name(&s.wallpaper.dark).into());
    ui.set_light_thumb(img(&s.wallpaper.light));
    ui.set_dark_thumb(img(&s.wallpaper.dark));
}

fn form(ui: &Panel) -> Form {
    Form {
        mode: ui.get_mode(),
        light_at: ui.get_light_at().into(),
        dark_at: ui.get_dark_at().into(),
        lat: ui.get_lat().into(),
        lon: ui.get_lon().into(),
        sunrise_off: ui.get_sunrise_off(),
        sunset_off: ui.get_sunset_off(),
        wallpaper_on: ui.get_wallpaper_on(),
        hotkey_on: ui.get_hotkey_on(),
        autostart: ui.get_autostart(),
        rainmeter_on: ui.get_rainmeter_on(),
        light_layout: ui.get_light_layout().into(),
        dark_layout: ui.get_dark_layout().into(),
        light_charging: ui.get_light_charging(),
        dark_saver: ui.get_dark_saver(),
        on_the_go: ui.get_on_the_go(),
        auto_update: ui.get_auto_update(),
    }
}

fn sun_line(s: &Settings) -> String {
    let (Some(lat), Some(lon)) = (s.sun.lat, s.sun.lon) else { return "Set a location to follow the sun".into() };
    match schedule::sun_day(lat, lon, Local::now().date_naive(), &Local) {
        SunDay::Normal { rise, set } => format!("Sunrise {} \u{b7} Sunset {}", rise.format("%H:%M"), set.format("%H:%M")),
        SunDay::PolarDay => "The sun doesn't set today".into(),
        SunDay::PolarNight => "The sun doesn't rise today".into(),
    }
}

fn hwnd(ui: &Panel) -> Option<HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    ui.window()
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as _)),
            _ => None,
        })
        .flatten()
}

fn foreground_is_ours() -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        pid == windows::Win32::System::Threading::GetCurrentProcessId()
    }
}

/// winit creates the native window a moment after `show`; retry until it exists.
fn place_when_ready(weak: slint::Weak<Panel>) {
    slint::Timer::single_shot(std::time::Duration::from_millis(10), move || {
        let Some(ui) = weak.upgrade() else { return };
        if hwnd(&ui).is_none() {
            return place_when_ready(weak);
        }
        place(&ui);
        ui.set_shown(true);
    });
}

/// Bottom-right (or whichever corner is nearest the tray icon), 12 px in from the work area.
fn place(ui: &Panel) {
    let Some(h) = hwnd(ui) else { return };
    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h, DWMWA_WINDOW_CORNER_PREFERENCE, (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let icon = tray().and_then(|t| {
            let id = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: t, uID: 1, ..Default::default() };
            Shell_NotifyIconGetRect(&id).ok()
        });
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mon = match icon {
            Some(r) => MonitorFromRect(&r, MONITOR_DEFAULTTOPRIMARY),
            None => MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY),
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        let scale = ui.window().scale_factor();
        let gap = (12.0 * scale) as i32;
        ui.set_max_h((work.bottom - work.top) as f32 / scale - 24.0);
        let (w, hgt) = ((360.0 * scale) as i32, (ui.get_content_h().min(ui.get_max_h()) * scale) as i32);
        let (cx, cy) = icon.map_or((work.right, work.bottom), |r| ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
        let x = if cx > (work.left + work.right) / 2 { work.right - gap - w } else { work.left + gap };
        let y = if cy > (work.top + work.bottom) / 2 { work.bottom - gap - hgt } else { work.top + gap };
        ui.window().set_position(slint::PhysicalPosition::new(x, y));
        let _ = SetForegroundWindow(h);
    }
}

/// Windows location service, 10 s timeout. Runs on a worker thread.
fn locate() -> Option<(f64, f64)> {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    use windows::Foundation::TimeSpan;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    if Geolocator::RequestAccessAsync().ok()?.join().ok()? != GeolocationAccessStatus::Allowed {
        return None;
    }
    let pos = Geolocator::new()
        .ok()?
        .GetGeopositionAsyncWithAgeAndTimeout(TimeSpan::from_hours(1), TimeSpan::from_seconds(10))
        .ok()?
        .join()
        .ok()?;
    let p = pos.Coordinate().ok()?.Point().ok()?.Position().ok()?;
    Some((p.Latitude, p.Longitude))
}

fn pick_image(owner: Option<HWND>) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filter = [COMDLG_FILTERSPEC { pszName: w!("Images"), pszSpec: w!("*.jpg;*.jpeg;*.png;*.bmp") }];
        d.SetFileTypes(&filter).ok()?;
        d.Show(owner).ok()?;
        let name = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        path.map(PathBuf::from)
    }
}

/// Small thumbnail via the shell's thumbnail cache: no image decoder linked in, little RAM.
fn thumb(path: &Path) -> Option<Image> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: 240, cy: 136 }, SIIGBF_RESIZETOFIT).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hbm.into(), size_of::<BITMAP>() as i32, Some((&mut bm as *mut BITMAP).cast()));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, hbm, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hbm.into());
        if rows == 0 {
            return None;
        }
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2); // BGRA -> RGBA
            p[3] = 255;
        }
        Some(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w as u32, h as u32)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        Form {
            mode: 1,
            light_at: "06:45".into(),
            dark_at: "19:10".into(),
            lat: "".into(),
            lon: "".into(),
            sunrise_off: 0,
            sunset_off: -30,
            wallpaper_on: true,
            hotkey_on: true,
            autostart: true,
            rainmeter_on: true,
            light_layout: "Day".into(),
            dark_layout: "Night".into(),
            light_charging: false,
            dark_saver: false,
            on_the_go: false,
            auto_update: true,
        }
    }

    #[test]
    fn apply_form_valid_schedule() {
        let mut base = Settings::default();
        base.wallpaper.light = Some("C:\\day.jpg".into());
        let s = apply_form(&form(), &base).unwrap();
        assert_eq!(s.mode, Mode::Schedule);
        assert_eq!(s.light_at, NaiveTime::from_hms_opt(6, 45, 0).unwrap());
        assert_eq!(s.dark_at, NaiveTime::from_hms_opt(19, 10, 0).unwrap());
        assert_eq!(s.sun.sunset_offset_min, -30);
        assert!(s.wallpaper.enabled && s.hotkey.enabled && s.start_with_windows);
        assert_eq!(s.wallpaper.light, Some("C:\\day.jpg".into()), "paths are kept");
        assert_eq!((s.sun.lat, s.sun.lon), (None, None), "empty location stays unset");
        assert!(s.rainmeter.enabled);
        assert_eq!((s.rainmeter.light_layout.as_str(), s.rainmeter.dark_layout.as_str()), ("Day", "Night"));
    }

    #[test]
    fn apply_form_keeps_on_the_go_saved() {
        let saved = settings::Saved { scheme: "x".into(), threshold: 30, refresh_hz: Some(119) };
        let mut base = Settings::default();
        base.on_the_go = settings::OnTheGo { active: true, saved: Some(saved.clone()) };
        let f = Form { on_the_go: false, light_charging: true, ..form() };
        let s = apply_form(&f, &base).unwrap();
        assert!(!s.on_the_go.active);
        assert_eq!(s.on_the_go.saved, Some(saved));
        assert!(s.power.light_when_charging && !s.power.dark_with_energy_saver);
    }

    #[test]
    fn panel_save_keeps_what_the_tray_saved() {
        let dir = std::env::temp_dir().join(format!("duskshift-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let saved = settings::Saved { scheme: "x".into(), threshold: 30, refresh_hz: Some(119) };
        let mut file = Settings::default();
        file.on_the_go = settings::OnTheGo { active: true, saved: Some(saved.clone()) };
        settings::save(&path, &file).unwrap();
        // The panel's copy predates the tray's snapshot.
        let mut mine = Settings::default();
        mine.on_the_go.active = true;
        mine.wallpaper.enabled = true;
        save_keeping_tray_state(&path, &mine).unwrap();
        let (now, _) = settings::load(&path);
        assert_eq!(now.on_the_go.saved, Some(saved), "the tray's snapshot survives");
        assert!(now.wallpaper.enabled, "the panel's change is saved");
    }

    #[test]
    fn apply_form_sets_auto_check() {
        let mut base = Settings::default();
        base.updates.skipped = Some("2.2.0".into());
        let s = apply_form(&Form { auto_update: false, ..form() }, &base).unwrap();
        assert!(!s.updates.auto_check);
        assert_eq!(s.updates.skipped.as_deref(), Some("2.2.0"), "the skip is kept");
    }

    #[test]
    fn panel_save_keeps_the_skipped_version() {
        let dir = std::env::temp_dir().join(format!("duskshift-panel-skip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let mut file = Settings::default();
        file.updates.skipped = Some("2.2.0".into()); // saved by the update dialog
        settings::save(&path, &file).unwrap();
        let mut mine = Settings::default(); // the panel's copy predates the skip
        mine.updates.auto_check = false;
        save_keeping_tray_state(&path, &mine).unwrap();
        let (now, _) = settings::load(&path);
        assert_eq!(now.updates.skipped.as_deref(), Some("2.2.0"), "the skip survives");
        assert!(!now.updates.auto_check, "the panel's change is saved");
    }

    #[test]
    fn apply_form_bad_time() {
        let mut f = form();
        f.dark_at = "25:00".into();
        let e = apply_form(&f, &Settings::default()).unwrap_err();
        assert_eq!(e, FormErrors { time: TIME_ERROR.into(), location: String::new() });
        f.dark_at = "7".into();
        assert!(apply_form(&f, &Settings::default()).is_err());
    }

    #[test]
    fn apply_form_location() {
        let mut f = form();
        f.mode = 0;
        f.lat = "23.81".into();
        f.lon = " 90.41 ".into();
        let s = apply_form(&f, &Settings::default()).unwrap();
        assert_eq!((s.mode, s.sun.lat, s.sun.lon), (Mode::Sun, Some(23.81), Some(90.41)));
        f.lat = "200".into();
        assert_eq!(apply_form(&f, &Settings::default()).unwrap_err().location, LOCATION_ERROR);
        f.lat = "abc".into();
        assert_eq!(apply_form(&f, &Settings::default()).unwrap_err().location, LOCATION_ERROR);
    }

    #[test]
    fn hidden_invalid_field_does_not_block_save() {
        let mut base = Settings::default();
        base.sun.lat = Some(10.0);
        let mut f = form(); // schedule mode
        f.lat = "200".into(); // hidden in schedule mode
        f.autostart = true;
        let s = apply_form(&f, &base).expect("schedule mode ignores the hidden location");
        assert!(s.start_with_windows);
        assert_eq!(s.sun.lat, Some(10.0), "invalid hidden value keeps the saved one");

        let mut f = form();
        f.mode = 0; // sun: times are hidden
        f.lat = "23.81".into();
        f.lon = "90.41".into();
        f.light_at = "99:99".into();
        let s = apply_form(&f, &base).expect("sun mode ignores the hidden times");
        assert_eq!((s.mode, s.light_at), (Mode::Sun, base.light_at));
    }

    #[test]
    fn capture_combo_cases() {
        assert_eq!(capture_combo("d", false, false, true, true), KeyCapture::Combo("Win+Shift+D".into()));
        assert_eq!(capture_combo("\u{F70F}", true, true, false, false), KeyCapture::Combo("Ctrl+Alt+F12".into()));
        assert_eq!(capture_combo("7", false, true, false, false), KeyCapture::Combo("Alt+7".into()));
        assert_eq!(capture_combo("\u{10}", false, false, true, false), KeyCapture::Ignore); // Shift alone
        assert_eq!(capture_combo("\u{17}", false, false, false, true), KeyCapture::Ignore); // Win alone
        assert_eq!(capture_combo("d", false, false, false, false), KeyCapture::Invalid);
        assert_eq!(capture_combo("d", false, false, true, false), KeyCapture::Invalid);
    }

    #[test]
    fn status_line_cases() {
        assert_eq!(status_line(true, Some(7 * 60)), "Dark until 07:00");
        assert_eq!(status_line(false, Some(19 * 60 + 5)), "Light until 19:05");
        assert_eq!(status_line(false, None), "Light (manual)");
    }
}
