//! Applying a theme and a wallpaper to Windows.

use crate::schedule::Theme;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum WallpaperError {
    Missing,
    Api(windows::core::Error),
}

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, MSG, PM_NOREMOVE, PeekMessageW, SMTO_ABORTIFHUNG, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SendMessageTimeoutW,
    SystemParametersInfoW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, PCWSTR, w};

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const APPS: PCWSTR = w!("AppsUseLightTheme");
const SYSTEM: PCWSTR = w!("SystemUsesLightTheme");

fn read_light(value: PCWSTR) -> Theme {
    let mut data = 1u32; // missing value = Windows default, light
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER, PERSONALIZE, value, RRF_RT_REG_DWORD, None,
            Some((&mut data as *mut u32).cast()), Some(&mut size),
        );
    }
    if data == 0 { Theme::Dark } else { Theme::Light }
}

fn write_light(value: PCWSTR, t: Theme) -> windows::core::Result<()> {
    let data: u32 = (t == Theme::Light) as u32;
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, value, REG_DWORD.0, Some((&data as *const u32).cast()), 4).ok()
    }
}

/// (apps theme, system theme) from the Personalize registry key.
pub fn read_theme() -> (Theme, Theme) {
    (read_light(APPS), read_light(SYSTEM))
}

/// Sets both values to `t` and broadcasts `ImmersiveColorSet`. `Ok(false)` if already set: no write.
pub fn apply_theme(t: Theme) -> windows::core::Result<bool> {
    if read_theme() == (t, t) {
        return Ok(false);
    }
    write_light(APPS, t)?;
    write_light(SYSTEM, t)?;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG, 200, None,
        );
    }
    Ok(true)
}

pub fn apply_wallpaper(path: &Path) -> Result<(), WallpaperError> {
    if !path.is_file() {
        return Err(WallpaperError::Missing);
    }
    // The fade loads shell COM code, plus whatever security software hooks into it, and a crash in
    // there killed the tray mid-switch. So it runs in a short-lived copy of this exe.
    if let Ok(exe) = std::env::current_exe() {
        run_helper(Command::new(exe).arg(FADE_ARG).arg(path), Duration::from_secs(3));
    }
    // The helper can crash, hang, or report success and change nothing. Check, and fall back to the
    // plain snap so the cache in the tray never records a wallpaper that isn't there.
    if is_current(path) {
        return Ok(());
    }
    let wide = HSTRING::from(path.as_os_str());
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .map_err(WallpaperError::Api)?;
    }
    if is_current(path) { Ok(()) } else { Err(WallpaperError::Api(windows::core::Error::from_thread())) }
}

/// Runs `cmd` and waits for it to exit, at most `timeout`; then it's killed.
fn run_helper(cmd: &mut Command, timeout: Duration) {
    let Ok(mut child) = cmd.spawn() else { return };
    let end = Instant::now() + timeout;
    while let Ok(None) = child.try_wait() {
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        // Answers messages sent to our window (the wallpaper change broadcasts one and waits for
        // every window), and leaves posted ones in the queue.
        unsafe {
            let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `duskshift.exe --fade <image>`: cross-fades to the image and exits. Run by `apply_wallpaper`.
pub const FADE_ARG: &str = "--fade";

/// Cross-fade trick: 0x52C makes Progman create the slideshow-style wallpaper layer, then
/// IActiveDesktop with a buffered refresh fades into the new image. SPI_SETDESKWALLPAPER and
/// IDesktopWallpaper both snap. 0x52C is undocumented: if Windows drops it, this just snaps.
pub fn fade(path: &Path) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_NORMAL};
    const ACTIVE_DESKTOP: windows::core::GUID = windows::core::GUID::from_u128(0x75048700_ef1f_11d0_9888_006097deacf9);
    const AD_APPLY_ALL_FORCE_BUFFERED: u32 = 0x7 | 0x8 | 0x10;
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            SendMessageTimeoutW(progman, 0x52C, WPARAM(0), LPARAM(0), SMTO_NORMAL, 500, None);
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // the process exits right after: no uninitialize
        let _ = CoCreateInstance::<_, IActiveDesktop>(&ACTIVE_DESKTOP, None, CLSCTX_INPROC_SERVER).and_then(|ad| {
            let wide = HSTRING::from(path.as_os_str());
            ad.SetWallpaper(PCWSTR(wide.as_ptr()), 0).ok()?;
            let _ = ad.ApplyChanges(AD_APPLY_ALL_FORCE_BUFFERED); // E_FAIL on Win11 (no HTML desktop), but it applies
            Ok(())
        });
    }
}

fn is_current(path: &Path) -> bool {
    current_wallpaper().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
}

use active_desktop::IActiveDesktop;

/// Shell's legacy IActiveDesktop; not in the windows crate's metadata. Only the first three methods are used.
#[allow(non_snake_case)]
mod active_desktop {
    use windows::core::{HRESULT, IUnknown, PCWSTR, PWSTR};
    #[windows::core::interface("F490EB00-1240-11D1-9888-006097DEACF9")]
    pub unsafe trait IActiveDesktop: IUnknown {
        pub fn ApplyChanges(&self, flags: u32) -> HRESULT;
        pub fn GetWallpaper(&self, buf: PWSTR, cch: u32, flags: u32) -> HRESULT;
        pub fn SetWallpaper(&self, path: PCWSTR, reserved: u32) -> HRESULT;
    }
}

#[test]
#[ignore] // manual: DUSKSHIFT_WP=<image> cargo test fade_demo -- --ignored
fn fade_demo() {
    let p = std::path::PathBuf::from(std::env::var("DUSKSHIFT_WP").unwrap());
    fade(&p);
    assert!(is_current(&p), "Windows must now show this wallpaper");
}

/// The wallpaper path Windows currently reports, if any.
pub fn current_wallpaper() -> Option<std::path::PathBuf> {
    let mut buf = [0u16; 260];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), Default::default(),
        )
        .ok()?;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (len > 0).then(|| String::from_utf16_lossy(&buf[..len]).into())
}

pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Rainmeter.exe from the installer's registry key, else the default install folder. Must exist.
pub fn rainmeter_exe() -> Option<PathBuf> {
    let from_registry = [w!(r"SOFTWARE\WOW6432Node\Rainmeter"), w!(r"SOFTWARE\Rainmeter")].into_iter().find_map(|key| {
        let mut buf = [0u16; 260];
        let mut size = (buf.len() * 2) as u32;
        let ok = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key, None, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
        };
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        ok.is_ok().then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    });
    let program_files = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Rainmeter"));
    [from_registry, program_files].into_iter().flatten().map(|dir| dir.join("Rainmeter.exe")).find(|exe| exe.is_file())
}

/// Folder names in `<appdata>\\Rainmeter\\Layouts`, sorted.
pub fn rainmeter_layouts(appdata: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(appdata.join("Rainmeter").join("Layouts")) else { return Vec::new() };
    let mut names: Vec<String> = dir
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Sends `!LoadLayout "<name>"` to Rainmeter (starts it if it isn't running).
/// Not through ShellExecuteW: that runs shell code inside the tray (see `apply_wallpaper`).
pub fn load_layout(exe: &Path, name: &str) -> std::io::Result<()> {
    Command::new(exe).raw_arg(format!("!LoadLayout \"{name}\"")).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_from_dir() {
        let root = std::env::temp_dir().join(format!("duskshift-layouts-{}", std::process::id()));
        let layouts = root.join("Rainmeter").join("Layouts");
        std::fs::create_dir_all(layouts.join("DuskLight")).unwrap();
        std::fs::create_dir_all(layouts.join("DuskDark")).unwrap();
        std::fs::write(layouts.join("x.txt"), "").unwrap();
        assert_eq!(rainmeter_layouts(&root), ["DuskDark", "DuskLight"]);
        assert!(rainmeter_layouts(&root.join("missing")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_hung_or_missing_helper_does_not_hold_up_the_tray() {
        let t = Instant::now();
        run_helper(Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()), Duration::from_millis(300));
        run_helper(&mut Command::new("duskshift-no-such.exe"), Duration::from_secs(30));
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn apply_wallpaper_missing_file_is_err_not_panic() {
        let p = std::env::temp_dir().join("duskshift-nope-does-not-exist.jpg");
        assert!(matches!(apply_wallpaper(&p), Err(WallpaperError::Missing)));
    }

    /// Flips the real Windows theme and back. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn real_theme_roundtrip() {
        let (orig, _) = read_theme();
        assert!(apply_theme(orig.flip()).unwrap());
        assert_eq!(read_theme(), (orig.flip(), orig.flip()));
        assert!(!apply_theme(orig.flip()).unwrap());
        std::thread::sleep(std::time::Duration::from_secs(2));
        apply_theme(orig).unwrap();
        assert_eq!(read_theme(), (orig, orig));
    }
}
