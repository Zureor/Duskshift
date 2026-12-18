//! Applying a theme and a wallpaper to Windows.

use crate::schedule::Theme;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[derive(Debug)]
pub enum WallpaperError {
    Missing,
    Api(windows::core::Error),
}

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SendMessageTimeoutW,
    SystemParametersInfoW, WM_SETTINGCHANGE,
};
use windows::core::{PCWSTR, w};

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
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
    .map_err(WallpaperError::Api)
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

#[cfg(test)]
mod tests {
    use super::*;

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
