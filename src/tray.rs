//! Tray process: hidden window, notify icon, reconcile loop. Sleeps in GetMessageW between events.

use crate::menu::{self, Cmd, SunInfo};
use crate::power;
use crate::schedule::{self, PowerInputs, Rules, SunDay, Theme};
use crate::settings::{self, Mode, Settings};
use crate::switch;
use crate::update;
use chrono::{DateTime, Duration, Local, Timelike};
use windows::Win32::Graphics::Dwm::{DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::Win32::Foundation::{COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const WM_APP_SHOW_MENU: u32 = WM_APP + 1;
pub const WM_APP_RELOAD: u32 = WM_APP + 2;
pub const WM_APP_GET_STATE: u32 = WM_APP + 3;
pub const WM_APP_TOGGLE: u32 = WM_APP + 4;
pub const WM_APP_TRAY: u32 = WM_APP + 5;
/// Internal: re-run reconcile (queued when a power/timer/clock event arrived while busy).
pub const WM_APP_RECONCILE: u32 = WM_APP + 6;
pub const CLASS: PCWSTR = w!("DuskShiftTray");
const TIMER_SWITCH: usize = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const GLYPH_SUN: u16 = 0xE706;
const GLYPH_MOON: u16 = 0xE708;

#[derive(Clone, Copy)]
pub enum Notice {
    Theme,
    Wallpaper,
    Settings,
    Refresh,
}

/// Which notices were already shown this session.
#[derive(Default)]
pub struct Notices(u8);

impl Notices {
    /// True the first time a kind is asked for.
    pub fn once(&mut self, kind: Notice) -> bool {
        let bit = 1 << kind as u8;
        let first = self.0 & bit == 0;
        self.0 |= bit;
        first
    }
}

pub struct State {
    pub settings: Settings,
    /// Manual override: theme held until the instant.
    pub override_: Option<(Theme, DateTime<Local>)>,
    /// (apps, system) as last read or written by us.
    pub last_theme: (Theme, Theme),
    pub next: Option<DateTime<Local>>,
    pub hotkey_failed: bool,
    pub last_wallpaper: Option<PathBuf>,
    /// Power inputs the theme was last decided with; a change clears the override.
    pub power: PowerInputs,
    /// What the power rules decided last (`rule_key`); a change clears the override.
    rule: (Option<Theme>, bool),
    notices: Notices,
    /// The file exists but couldn't be read: never save defaults over it.
    save_blocked: bool,
    icon: HICON,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` on the state. `None` if the state is already borrowed: a re-entrant message
/// (e.g. the WM_SETTINGCHANGE our own broadcast delivers to us), which is safe to drop.
/// The state is borrowed further up this thread's stack (a sent message arrived mid-work).
fn busy() -> bool {
    STATE.with(|s| s.try_borrow().is_err())
}

/// What to post back to ourselves when `msg` arrives while busy, so it isn't lost.
fn requeue(msg: u32) -> Option<u32> {
    match msg {
        WM_APP_RELOAD => Some(WM_APP_RELOAD),
        WM_APP_TOGGLE | WM_HOTKEY | WM_APP_TRAY => Some(WM_APP_TOGGLE),
        WM_POWERBROADCAST | WM_TIMER | WM_TIMECHANGE | WM_DISPLAYCHANGE | WM_APP_RECONCILE => Some(WM_APP_RECONCILE),
        _ => None,
    }
}

/// Runs `f` on the state, or posts the work back to ourselves if the state is busy.
fn run_or_requeue(hwnd: HWND, msg: u32, f: impl FnOnce(&mut State)) {
    if with_state(f).is_none() && busy() {
        if let Some(m) = requeue(msg) {
            unsafe {
                let _ = PostMessageW(Some(hwnd), m, WPARAM(0), LPARAM(0));
            }
        }
    }
}

thread_local! {
    /// Last packed state for WM_APP_GET_STATE, readable while the state is busy.
    static PACKED: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// The shell's "TaskbarCreated" message id, kept outside the state so it's never missed.
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Latest power notifications, kept outside the state so none is lost while it's busy.
    static ON_AC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Energy Saver (24H2+) and the older Battery Saver signal; on if either says so.
    static ENERGY_SAVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BATTERY_SAVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn run() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _mutex = CreateMutexW(None, false, w!("Local\\DuskShift.Tray"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(CLASS, PCWSTR::null()) {
                let _ = PostMessageW(Some(h), WM_APP_SHOW_MENU, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&wc);
        // Hidden top-level window (not HWND_MESSAGE): it must receive broadcasts.
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW, CLASS, w!("DuskShift"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None,
        ) else {
            return;
        };
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps).is_ok() {
            ON_AC.set(sps.ACLineStatus != 0); // 1 online, 255 unknown (treated as plugged in)
        }
        for g in [GUID_CONSOLE_DISPLAY_STATE, GUID_ACDC_POWER_SOURCE, power::GUID_ENERGY_SAVER_STATUS, GUID_POWER_SAVING_STATUS] {
            let _ = RegisterPowerSettingNotification(HANDLE(hwnd.0), &g, DEVICE_NOTIFY_WINDOW_HANDLE);
        }

        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let (settings, note) = settings::load(&settings::default_path());
        let st = State {
            settings,
            override_: None,
            last_theme: switch::read_theme(),
            next: None,
            hotkey_failed: false,
            last_wallpaper: switch::current_wallpaper(),
            power: PowerInputs::default(),
            rule: (None, false),
            notices: Notices::default(),
            save_blocked: note == settings::LoadNote::Unreadable,
            icon: HICON::default(),
        };
        STATE.with(|s| *s.borrow_mut() = Some(st));
        with_state(|st| {
            add_icon(st, hwnd);
            settings_note(st, hwnd, note);
            register_hotkey(st, hwnd);
            reconcile(st, hwnd);
            if st.settings.updates.auto_check {
                start_check(false, std::time::Duration::from_secs(60)); // let login and the network settle
            }
            if st.settings.mode == Mode::Sun && st.settings.rules().is_none() {
                open_settings(hwnd); // Sun mode can't run without a location: ask once at startup
            }
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_TRAY => match (lp.0 & 0xFFFF) as u32 {
            NIN_SELECT | NIN_KEYSELECT => run_or_requeue(hwnd, msg, |st| manual_toggle(st, hwnd)),
            WM_CONTEXTMENU => show_menu(hwnd),
            _ => {}
        },
        WM_APP_SHOW_MENU => show_menu(hwnd),
        WM_MEASUREITEM => {
            menu::measure(unsafe { &mut *(lp.0 as *mut MEASUREITEMSTRUCT) });
            return LRESULT(1);
        }
        WM_DRAWITEM => {
            menu::draw(unsafe { &*(lp.0 as *const DRAWITEMSTRUCT) });
            return LRESULT(1);
        }
        // Menu windows: ask DWM for Win11 rounded corners (owner-drawn menus can lose them).
        WM_ENTERIDLE if wp.0 as u32 == MSGF_MENU => {
            let pref = DWMWCP_ROUND;
            unsafe {
                let _ = DwmSetWindowAttribute(
                    HWND(lp.0 as _), DWMWA_WINDOW_CORNER_PREFERENCE, (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                    size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                );
            }
        }
        WM_HOTKEY | WM_APP_TOGGLE => run_or_requeue(hwnd, msg, |st| manual_toggle(st, hwnd)),
        WM_APP_RELOAD => run_or_requeue(hwnd, msg, |st| reload(st, hwnd)),
        WM_APP_GET_STATE => return LRESULT(PACKED.get()),
        WM_TIMER if wp.0 == TIMER_SWITCH => run_or_requeue(hwnd, msg, |st| reconcile(st, hwnd)),
        WM_TIMECHANGE | WM_DISPLAYCHANGE | WM_APP_RECONCILE => run_or_requeue(hwnd, msg, |st| reconcile(st, hwnd)),
        WM_POWERBROADCAST => {
            let resumed = match wp.0 as u32 {
                PBT_APMRESUMEAUTOMATIC => true,
                PBT_POWERSETTINGCHANGE => unsafe {
                    let pbs = &*(lp.0 as *const POWERBROADCAST_SETTING);
                    let v = (pbs.DataLength >= 4).then(|| pbs.Data.as_ptr().cast::<u32>().read_unaligned());
                    match (pbs.PowerSetting, v) {
                        (g, _) if g == GUID_CONSOLE_DISPLAY_STATE => pbs.Data[0] != 0,
                        (g, Some(v)) if g == GUID_ACDC_POWER_SOURCE => ON_AC.replace(v == 0) != (v == 0),
                        (g, Some(v)) if g == power::GUID_ENERGY_SAVER_STATUS => ENERGY_SAVER.replace(v > 0) != (v > 0),
                        (g, Some(v)) if g == GUID_POWER_SAVING_STATUS => BATTERY_SAVER.replace(v > 0) != (v > 0),
                        _ => false,
                    }
                },
                _ => false,
            };
            if resumed {
                run_or_requeue(hwnd, msg, |st| reconcile(st, hwnd));
            }
            return LRESULT(1);
        }
        WM_SETTINGCHANGE if lp.0 != 0 => {
            if unsafe { PCWSTR(lp.0 as _).to_string() }.is_ok_and(|s| s == "ImmersiveColorSet") {
                with_state(|st| external_change(st, hwnd));
            }
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => {
            if msg != 0 && msg == TASKBAR_CREATED.get() {
                if with_state(|st| add_icon(st, hwnd)).is_none() && busy() {
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), msg, wp, lp);
                    }
                }
            }
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
    }
    LRESULT(0)
}

/// Re-evaluates the schedule, applies the theme, and arms the timer for the next switch.
pub fn reconcile(st: &mut State, hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_SWITCH);
    }
    st.next = None;
    sync_on_the_go(st, hwnd);
    let inputs = PowerInputs {
        on_ac: ON_AC.get(),
        energy_saver: ENERGY_SAVER.get() || BATTERY_SAVER.get(),
        on_the_go: st.settings.on_the_go.active,
    };
    st.power = inputs;
    let p = &st.settings.power;
    let key = rule_key(p.light_when_charging, p.dark_with_energy_saver, inputs);
    if key != st.rule {
        st.rule = key;
        st.override_ = None; // the power rules now say something else: they decide again
    }
    let now = Local::now();
    if st.override_.is_some_and(|(_, until)| now >= until) {
        st.override_ = None;
    }
    let rules = st.settings.rules();
    let scheduled = rules.as_ref().map(|r| schedule::desired_theme(r, &now));
    match pick(st.override_.map(|o| o.0), power_rule(st), scheduled) {
        Some(theme) => apply(st, hwnd, theme),
        None => sync_wallpaper(st, hwnd),
    }
    if let Some(rules) = rules {
        let next = schedule::next_switch(&rules, &now);
        // +500 ms so a timer that fires a little early still lands after the switch instant.
        let ms = ((next - now).num_milliseconds() + 500).clamp(1000, 24 * 3600 * 1000);
        unsafe {
            SetTimer(Some(hwnd), TIMER_SWITCH, ms as u32, None);
        }
        st.next = Some(next);
    }
    update_icon(st, hwnd);
}

/// The theme to show: a manual override, else a power rule, else the schedule.
fn pick(override_: Option<Theme>, power: Option<Theme>, schedule: Option<Theme>) -> Option<Theme> {
    override_.or(power).or(schedule)
}

/// What the power rules say, and whether On the go is on. Raw inputs aren't enough: with both
/// toggles off, unplugging must not cancel a manual toggle (it didn't before power rules).
fn rule_key(light_when_charging: bool, dark_with_energy_saver: bool, p: PowerInputs) -> (Option<Theme>, bool) {
    (schedule::power_theme(light_when_charging, dark_with_energy_saver, p), p.on_the_go)
}

fn power_rule(st: &State) -> Option<Theme> {
    let p = &st.settings.power;
    schedule::power_theme(p.light_when_charging, p.dark_with_energy_saver, st.power)
}

/// How long a manual theme holds: until the next scheduled switch, or, with no schedule but a
/// power rule in charge, until the power inputs change. `None`: nothing to hold against.
fn override_until(st: &State) -> Option<DateTime<Local>> {
    let now = Local::now();
    match st.settings.rules() {
        Some(rules) => Some(schedule::next_switch(&rules, &now)),
        None => power_rule(st).map(|_| now + Duration::days(3650)),
    }
}

/// Makes Windows match `on_the_go`: saves what it changes before changing it, and puts it back
/// when it's turned off.
fn sync_on_the_go(st: &mut State, hwnd: HWND) {
    let otg = st.settings.on_the_go.clone();
    match (otg.active, otg.saved) {
        (true, None) => {
            let snap = power::snapshot();
            let keep = snap.clone();
            // Change nothing unless the originals are on disk: otherwise a later reload could lose
            // them and On the go would "restore" its own forced values.
            if save_change(st, move |s| s.on_the_go.saved = Some(keep.clone())) {
                force_on_the_go(st, hwnd, &snap);
            } else {
                st.settings.on_the_go.saved = None;
            }
        }
        (true, Some(saved)) => force_on_the_go(st, hwnd, &saved),
        (false, Some(saved)) => {
            // The built-in screen may be off (lid closed): keep `saved` and retry on the next
            // reconcile (display changes trigger one) until the refresh rate is back.
            if power::restore(&saved) {
                save_change(st, |s| s.on_the_go.saved = None);
            }
        }
        (false, None) => {}
    }
}

fn force_on_the_go(st: &mut State, hwnd: HWND, saved: &settings::Saved) {
    let refresh_skipped = saved.refresh_hz.is_none() || !power::force(saved, ON_AC.get());
    if refresh_skipped && st.notices.once(Notice::Refresh) {
        balloon(hwnd, "On the go couldn't set the screen to 60 Hz. Energy Saver and dark mode are on.");
    }
}

pub fn manual_toggle(st: &mut State, hwnd: HWND) {
    let target = switch::read_theme().0.flip();
    apply(st, hwnd, target);
    if let Some(until) = override_until(st) {
        st.override_ = Some((target, until));
    }
    update_icon(st, hwnd);
}

fn reload(st: &mut State, hwnd: HWND) {
    let (settings, note) = settings::load(&settings::default_path());
    if note == settings::LoadNote::Unreadable {
        return; // locked for a moment: keep what we have
    }
    st.settings = settings;
    st.save_blocked = false;
    settings_note(st, hwnd, note);
    let _ = settings::set_autostart(st.settings.start_with_windows);
    register_hotkey(st, hwnd);
    reconcile(st, hwnd);
}

/// The light/dark values changed outside DuskShift: hold them as a manual override, write nothing.
fn external_change(st: &mut State, hwnd: HWND) {
    let now_theme = switch::read_theme();
    if now_theme == st.last_theme {
        return; // accent/transparency change, or our own
    }
    st.last_theme = now_theme;
    if let Some(until) = override_until(st) {
        st.override_ = Some((now_theme.0, until));
    }
    update_icon(st, hwnd);
}

fn apply(st: &mut State, hwnd: HWND, theme: Theme) {
    match switch::apply_theme(theme) {
        Ok(true) => switch_rainmeter(st, theme),
        Ok(false) => {}
        Err(_) if st.notices.once(Notice::Theme) => balloon(hwnd, "Couldn't change the theme."),
        Err(_) => {}
    }
    st.last_theme = switch::read_theme();
    sync_wallpaper(st, hwnd);
    switch::trim_working_set();
}

/// Loads the theme's Rainmeter layout. Only called when the theme really changed.
fn switch_rainmeter(st: &State, theme: Theme) {
    let rm = &st.settings.rainmeter;
    if !rm.enabled {
        return;
    }
    if let Some(exe) = switch::rainmeter_exe() {
        let _ = switch::load_layout(&exe, if theme == Theme::Light { &rm.light_layout } else { &rm.dark_layout });
    }
}

/// Sets the wallpaper for the current theme if enabled and not already the one we set.
fn sync_wallpaper(st: &mut State, hwnd: HWND) {
    let wp = &st.settings.wallpaper;
    if !wp.enabled {
        st.last_wallpaper = None; // turning it back on re-applies, even with the same file
        return;
    }
    let Some(path) = (if st.last_theme.0 == Theme::Light { &wp.light } else { &wp.dark }).clone() else { return };
    if st.last_wallpaper.as_ref() == Some(&path) {
        return;
    }
    match switch::apply_wallpaper(&path) {
        Ok(()) => st.last_wallpaper = Some(path),
        Err(switch::WallpaperError::Missing) if st.notices.once(Notice::Wallpaper) => {
            balloon(hwnd, "Wallpaper file not found, so only the theme changed. Pick a new image in Settings.");
        }
        Err(_) => {}
    }
}

fn show_menu(hwnd: HWND) {
    // The menu loop runs with the state *not* borrowed, so timers and broadcasts still get through.
    let Some(model) = with_state(|st| menu_model(st)) else { return };
    match menu::show(&model, hwnd) {
        Some(Cmd::Exit) => exit(hwnd),
        Some(cmd) => {
            with_state(|st| handle(st, hwnd, cmd));
        }
        None => {}
    }
    switch::trim_working_set();
}

fn menu_model(st: &State) -> menu::Model {
    let s = &st.settings;
    let sun = match st.settings.rules() {
        Some(Rules::Sun { lat, lon, sunrise_offset_min, sunset_offset_min }) => {
            Some(match schedule::sun_day(lat, lon, Local::now().date_naive(), &Local) {
                SunDay::Normal { rise, set } => SunInfo::Times(
                    (rise + Duration::minutes(sunrise_offset_min as i64)).time(),
                    (set + Duration::minutes(sunset_offset_min as i64)).time(),
                ),
                SunDay::PolarDay => SunInfo::AllDay(Theme::Light),
                SunDay::PolarNight => SunInfo::AllDay(Theme::Dark),
            })
        }
        _ => None,
    };
    menu::Model {
        theme: st.last_theme.0,
        mode: s.mode,
        light_at: s.light_at,
        dark_at: s.dark_at,
        sun,
        sun_needs_location: s.mode == Mode::Sun && s.rules().is_none(),
        wallpaper: s.wallpaper.enabled,
        rainmeter: switch::rainmeter_exe().map(|_| s.rainmeter.enabled),
        hotkey_hint: s.hotkey.enabled.then(|| s.hotkey.combo.clone()),
        on_the_go: s.on_the_go.active,
        light_charging: s.power.light_when_charging,
        dark_saver: s.power.dark_with_energy_saver,
    }
}

fn handle(st: &mut State, hwnd: HWND, cmd: Cmd) {
    let change: Box<dyn Fn(&mut Settings)> = match cmd {
        Cmd::Toggle => return manual_toggle(st, hwnd),
        Cmd::Settings => return open_settings(hwnd),
        Cmd::CheckUpdates => return start_check(true, std::time::Duration::ZERO),
        Cmd::Exit => return,
        Cmd::ModeSun => Box::new(|s| s.mode = Mode::Sun),
        Cmd::ModeSchedule => Box::new(|s| s.mode = Mode::Schedule),
        Cmd::ModeManual => Box::new(|s| s.mode = Mode::Manual),
        Cmd::LightAt(i) => Box::new(move |s| s.light_at = menu::light_steps()[i]),
        Cmd::DarkAt(i) => Box::new(move |s| s.dark_at = menu::dark_steps()[i]),
        Cmd::Wallpaper => Box::new(|s| s.wallpaper.enabled = !s.wallpaper.enabled),
        Cmd::Rainmeter => Box::new(|s| s.rainmeter.enabled = !s.rainmeter.enabled),
        Cmd::OnTheGo => Box::new(|s| s.on_the_go.active = !s.on_the_go.active),
        Cmd::LightCharging => Box::new(|s| s.power.light_when_charging = !s.power.light_when_charging),
        Cmd::DarkSaver => Box::new(|s| s.power.dark_with_energy_saver = !s.power.dark_with_energy_saver),
    };
    if matches!(cmd, Cmd::ModeSun | Cmd::ModeSchedule | Cmd::ModeManual) {
        st.override_ = None; // picking a mode means "follow it now"
    }
    save_change(st, change);
    reconcile(st, hwnd);
    if st.settings.mode == Mode::Sun && st.settings.rules().is_none() {
        open_settings(hwnd); // Sun mode needs a location first
    }
}

/// Applies one change to the file as it is now (the panel may have saved since our last reload,
/// and saving our copy whole would undo those edits), and to what we hold.
/// `true` if the change reached the file.
fn save_change(st: &mut State, change: impl Fn(&mut Settings)) -> bool {
    let edited = (!st.save_blocked).then(|| settings::edit(&settings::default_path(), &st.settings, &change)).flatten();
    let saved = edited.is_some();
    match edited {
        Some(s) => st.settings = s,
        None => change(&mut st.settings), // can't save right now: change only what we hold
    }
    saved
}

/// Set while an update check runs, so checks (and their dialogs) never overlap.
static CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Waits `delay`, then runs one update check, all on its own thread so its dialog never blocks
/// the tray. A check already running wins; this one is dropped.
fn start_check(manual: bool, delay: std::time::Duration) {
    use std::sync::atomic::Ordering;
    let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
        std::thread::sleep(delay);
        if CHECKING.swap(true, Ordering::AcqRel) {
            return;
        }
        update::check(manual);
        CHECKING.store(false, Ordering::Release);
        switch::trim_working_set();
    });
}

/// Spawns `duskshift.exe --settings` and lets it take the foreground.
fn open_settings(hwnd: HWND) {
    let Ok(exe) = std::env::current_exe() else { return balloon(hwnd, "Couldn't open settings.") };
    match std::process::Command::new(exe).arg("--settings").spawn() {
        Ok(child) => unsafe {
            let _ = AllowSetForegroundWindow(child.id());
        },
        Err(_) => balloon(hwnd, "Couldn't open settings."),
    }
}

fn register_hotkey(st: &mut State, hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), 1);
    }
    st.hotkey_failed = false;
    if !st.settings.hotkey.enabled {
        return;
    }
    st.hotkey_failed = match settings::parse_combo(&st.settings.hotkey.combo) {
        Some((mods, vk)) => unsafe { RegisterHotKey(Some(hwnd), 1, HOT_KEY_MODIFIERS(mods), vk).is_err() },
        None => true,
    };
}

fn exit(hwnd: HWND) {
    // Never leave the machine at 60 Hz with Energy Saver forced once DuskShift is gone.
    with_state(|st| {
        if st.settings.on_the_go.active {
            save_change(st, |s| s.on_the_go.active = false);
            sync_on_the_go(st, hwnd);
        }
    });
    unsafe {
        let nid = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = DestroyWindow(hwnd);
    }
}

fn tooltip(st: &State) -> String {
    let theme = if st.last_theme.0 == Theme::Dark { "Dark" } else { "Light" };
    if st.override_.is_none() && power_rule(st).is_some() {
        return format!("DuskShift \u{2014} {theme} (power rule)");
    }
    match st.next {
        Some(n) => format!("DuskShift \u{2014} {theme} until {}", n.format("%H:%M")),
        None => format!("DuskShift \u{2014} {theme} (manual)"),
    }
}

fn settings_note(st: &mut State, hwnd: HWND, note: settings::LoadNote) {
    if note == settings::LoadNote::BackedUp && st.notices.once(Notice::Settings) {
        balloon(hwnd, "Settings file couldn't be read, so defaults are in use. The old file is saved as settings.toml.bak.");
    }
}

/// Windows notification from the tray icon. Respects Focus/quiet time.
pub fn balloon(hwnd: HWND, text: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_WARNING | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    for (dst, src) in nid.szInfo.iter_mut().zip(text.encode_utf16().take(255)) {
        *dst = src;
    }
    for (dst, src) in nid.szInfoTitle.iter_mut().zip("DuskShift".encode_utf16()) {
        *dst = src;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn icon_data(st: &State, hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: st.icon,
        ..Default::default()
    };
    for (dst, src) in nid.szTip.iter_mut().zip(tooltip(st).encode_utf16().take(127)) {
        *dst = src;
    }
    nid
}

fn refresh_icon_handle(st: &mut State) {
    let (apps, system) = st.last_theme;
    let glyph = if apps == Theme::Light { GLYPH_SUN } else { GLYPH_MOON };
    let new = unsafe { glyph_icon(glyph, system == Theme::Dark) };
    if !st.icon.is_invalid() {
        unsafe {
            let _ = DestroyIcon(st.icon);
        }
    }
    st.icon = new;
}

fn add_icon(st: &mut State, hwnd: HWND) {
    refresh_icon_handle(st);
    let mut nid = icon_data(st, hwnd);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
}

fn update_icon(st: &mut State, hwnd: HWND) {
    let next = st.next.map(|n| (n.hour() * 60 + n.minute()) as u16);
    PACKED.set(pack_state(st.last_theme.0 == Theme::Dark, st.override_.is_some(), st.hotkey_failed, next));
    refresh_icon_handle(st);
    let nid = icon_data(st, hwnd);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Renders one Segoe Fluent Icons glyph into a small-icon-sized HICON, white or black.
unsafe fn glyph_icon(ch: u16, white: bool) -> HICON {
    unsafe {
        let px = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
        let dc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return HICON::default();
        };
        let old_bmp = SelectObject(dc, color.into());
        // ponytail: Win11 font; Win10 would need "Segoe MDL2 Assets" (unsupported per PRD).
        let font = CreateFontW(
            -px, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY, 0, w!("Segoe Fluent Icons"),
        );
        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        let mut rc = RECT { left: 0, top: 0, right: px, bottom: px };
        let mut text = [ch];
        DrawTextW(dc, &mut text, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);
        let _ = GdiFlush();
        // White-on-black coverage becomes alpha; colour is premultiplied white or black.
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (px * px) as usize);
        for p in pixels {
            let a = *p & 0xFF;
            *p = if white { a << 24 | a << 16 | a << 8 | a } else { a << 24 };
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        let mask_bits = vec![0u8; (((px + 15) / 16) * 2 * px) as usize];
        let mask = CreateBitmap(px, px, 1, 1, Some(mask_bits.as_ptr().cast()));
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        icon
    }
}

/// Packs tray state into an LRESULT for the panel: bit0 dark, bit1 override, bit2 hotkey failed,
/// bits 8-23 next switch in minutes since local midnight (0xFFFF = none).
pub fn pack_state(dark: bool, override_active: bool, hotkey_failed: bool, next_min: Option<u16>) -> isize {
    dark as isize | (override_active as isize) << 1 | (hotkey_failed as isize) << 2 | (next_min.unwrap_or(0xFFFF) as isize) << 8
}

pub fn unpack_state(v: isize) -> (bool, bool, bool, Option<u16>) {
    let next = ((v >> 8) & 0xFFFF) as u16;
    (v & 1 != 0, v & 2 != 0, v & 4 != 0, (next != 0xFFFF).then_some(next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_messages_are_requeued() {
        assert_eq!(requeue(WM_APP_RELOAD), Some(WM_APP_RELOAD));
        assert_eq!(requeue(WM_APP_TOGGLE), Some(WM_APP_TOGGLE));
        assert_eq!(requeue(WM_HOTKEY), Some(WM_APP_TOGGLE));
        assert_eq!(requeue(WM_APP_TRAY), Some(WM_APP_TOGGLE));
        // Power, timer and clock changes carry nothing we need later: reconcile instead.
        assert_eq!(requeue(WM_POWERBROADCAST), Some(WM_APP_RECONCILE));
        assert_eq!(requeue(WM_TIMER), Some(WM_APP_RECONCILE));
        assert_eq!(requeue(WM_TIMECHANGE), Some(WM_APP_RECONCILE));
        assert_eq!(requeue(WM_SETTINGCHANGE), None, "usually our own broadcast");
    }

    #[test]
    fn pick_prefers_override_then_power_then_schedule() {
        use Theme::{Dark as D, Light as L};
        assert_eq!(pick(Some(L), Some(D), Some(D)), Some(L));
        assert_eq!(pick(None, Some(D), Some(L)), Some(D));
        assert_eq!(pick(None, None, Some(L)), Some(L));
        assert_eq!(pick(None, None, None), None);
    }

    #[test]
    fn override_clears_only_when_the_power_decision_changes() {
        let p = |on_ac, energy_saver, on_the_go| PowerInputs { on_ac, energy_saver, on_the_go };
        // Both toggles off: unplugging or Energy Saver changes nothing (behaviour as before the update).
        assert_eq!(rule_key(false, false, p(true, false, false)), rule_key(false, false, p(false, true, false)));
        // "Light while charging" on: unplugging changes the decision.
        assert_ne!(rule_key(true, false, p(true, false, false)), rule_key(true, false, p(false, false, false)));
        // Turning a toggle on while it applies changes the decision.
        assert_ne!(rule_key(false, false, p(true, false, false)), rule_key(true, false, p(true, false, false)));
        // On the go flipping counts even while charging keeps the theme light.
        assert_ne!(rule_key(true, false, p(true, false, false)), rule_key(true, false, p(true, false, true)));
    }

    #[test]
    fn busy_only_while_state_is_borrowed() {
        assert!(!busy());
        STATE.with(|s| {
            let _g = s.borrow_mut();
            assert!(busy());
        });
        assert!(!busy());
    }

    #[test]
    fn notices_once_per_kind() {
        let mut n = Notices::default();
        assert!(n.once(Notice::Theme));
        assert!(!n.once(Notice::Theme), "second theme failure stays quiet");
        assert!(n.once(Notice::Wallpaper), "kinds are independent");
        assert!(!n.once(Notice::Wallpaper));
        assert!(n.once(Notice::Settings));
    }

    #[test]
    fn pack_unpack_roundtrip() {
        for case in [(true, false, true, Some(1140)), (false, true, false, None), (true, true, true, Some(0))] {
            assert_eq!(unpack_state(pack_state(case.0, case.1, case.2, case.3)), case);
        }
        assert_eq!((pack_state(false, false, false, None) >> 8) & 0xFFFF, 0xFFFF);
        assert_eq!(pack_state(true, false, false, Some(1)), 1 | (1 << 8));
    }
}
