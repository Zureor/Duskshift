//! Energy Saver threshold and the built-in screen's refresh rate, for On the go.

use crate::settings::Saved;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Graphics::Gdi::{
    CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY,
    ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplaySettingsW,
};
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadDCValueIndex, PowerSetActiveScheme, PowerWriteDCValueIndex,
};
use windows::Win32::System::SystemServices::{GUID_ENERGY_SAVER_BATTERY_THRESHOLD, GUID_ENERGY_SAVER_SUBGROUP};
use windows::core::{GUID, PCWSTR};

/// Energy Saver on or off (Windows 11 24H2+). Not in windows-rs. DWORD: 0 off, 1 standard, 2 high savings.
pub const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

const TARGET_HZ: u32 = 60;

/// The highest rate at or under `target`.
pub fn pick_rate(rates: &[u32], target: u32) -> Option<u32> {
    rates.iter().copied().filter(|&r| r <= target).max()
}

/// The rate On the go wants: about 60 Hz on battery, the rate from before while plugged in.
pub fn target_rate(rates: &[u32], before: u32, on_ac: bool) -> Option<u32> {
    if on_ac { Some(before) } else { pick_rate(rates, TARGET_HZ) }
}

/// What On the go is about to change. Changes nothing.
pub fn snapshot() -> Saved {
    let scheme = active_scheme().unwrap_or_default();
    let threshold = read_threshold(&scheme).unwrap_or(30);
    let refresh_hz = builtin_screen().and_then(|dev| {
        let cur = current_mode(&dev)?;
        pick_rate(&rates(&dev, &cur), TARGET_HZ)?;
        Some(cur.dmDisplayFrequency)
    });
    Saved { scheme: format!("{scheme:?}"), threshold, refresh_hz }
}

/// Energy Saver always on (on battery), and the built-in screen at about 60 Hz on battery or its
/// usual rate while plugged in. Only changes what isn't already so. `false` if the refresh rate
/// was wanted but couldn't be set.
pub fn force(saved: &Saved, on_ac: bool) -> bool {
    if let Ok(scheme) = GUID::try_from(saved.scheme.as_str()) {
        if read_threshold(&scheme) != Some(100) {
            write_threshold(&scheme, 100);
        }
    }
    let Some(before) = saved.refresh_hz else { return true };
    let Some(dev) = builtin_screen() else { return false };
    let Some(cur) = current_mode(&dev) else { return false };
    match target_rate(&rates(&dev, &cur), before, on_ac) {
        Some(hz) if hz == cur.dmDisplayFrequency => true,
        Some(hz) => set_rate(&dev, cur, hz),
        None => false,
    }
}

/// Puts back what `snapshot` saw. `false` if the refresh rate couldn't be put back yet (the
/// built-in screen is off, e.g. lid closed): call again later.
pub fn restore(saved: &Saved) -> bool {
    if let Ok(scheme) = GUID::try_from(saved.scheme.as_str()) {
        if read_threshold(&scheme) != Some(saved.threshold) {
            write_threshold(&scheme, saved.threshold);
        }
    }
    let Some(hz) = saved.refresh_hz else { return true };
    let Some(dev) = builtin_screen() else { return false };
    match current_mode(&dev) {
        Some(cur) if cur.dmDisplayFrequency == hz => true,
        Some(cur) => set_rate(&dev, cur, hz),
        None => false,
    }
}

fn active_scheme() -> Option<GUID> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p).is_err() || p.is_null() {
            return None;
        }
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p.cast())));
        Some(g)
    }
}

fn read_threshold(scheme: &GUID) -> Option<u32> {
    let mut v = 0u32;
    let err = unsafe {
        PowerReadDCValueIndex(
            None, Some(scheme), Some(&GUID_ENERGY_SAVER_SUBGROUP), Some(&GUID_ENERGY_SAVER_BATTERY_THRESHOLD), &mut v,
        )
    };
    (err == 0).then_some(v)
}

/// Writes the DC threshold, then re-applies the scheme if it's the active one so Windows notices.
fn write_threshold(scheme: &GUID, value: u32) {
    unsafe {
        let ok = PowerWriteDCValueIndex(
            None, scheme, Some(&GUID_ENERGY_SAVER_SUBGROUP), Some(&GUID_ENERGY_SAVER_BATTERY_THRESHOLD), value,
        ) == 0;
        if ok && active_scheme().as_ref() == Some(scheme) {
            let _ = PowerSetActiveScheme(None, Some(scheme));
        }
    }
}

/// GDI device name (e.g. `\\.\DISPLAY1`) of the active built-in screen, if any.
fn builtin_screen() -> Option<Vec<u16>> {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).ok().ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None)
            .ok()
            .ok()?;
        paths.truncate(np as usize);
        let internal = [
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
        ];
        let path = paths.iter().find(|p| internal.contains(&p.targetInfo.outputTechnology))?;
        let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        name.header.adapterId = path.sourceInfo.adapterId;
        name.header.id = path.sourceInfo.id;
        if DisplayConfigGetDeviceInfo(&mut name.header) != 0 {
            return None;
        }
        let len = name.viewGdiDeviceName.iter().position(|&c| c == 0).unwrap_or(32);
        let mut dev = name.viewGdiDeviceName[..len].to_vec();
        dev.push(0);
        Some(dev)
    }
}

fn mode(dev: &[u16], i: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR(dev.as_ptr()), i, &mut m) }.as_bool().then_some(m)
}

fn current_mode(dev: &[u16]) -> Option<DEVMODEW> {
    mode(dev, ENUM_CURRENT_SETTINGS)
}

/// Refresh rates offered at the current resolution and colour depth.
fn rates(dev: &[u16], cur: &DEVMODEW) -> Vec<u32> {
    (0..)
        .map_while(|i| mode(dev, ENUM_DISPLAY_SETTINGS_MODE(i)))
        .filter(|m| (m.dmPelsWidth, m.dmPelsHeight, m.dmBitsPerPel) == (cur.dmPelsWidth, cur.dmPelsHeight, cur.dmBitsPerPel))
        .map(|m| m.dmDisplayFrequency)
        .collect()
}

fn set_rate(dev: &[u16], mut m: DEVMODEW, hz: u32) -> bool {
    m.dmDisplayFrequency = hz;
    m.dmFields = DM_DISPLAYFREQUENCY;
    let r = unsafe { ChangeDisplaySettingsExW(PCWSTR(dev.as_ptr()), Some(&m), None, CDS_UPDATEREGISTRY, None) };
    r == DISP_CHANGE_SUCCESSFUL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_rate_is_low_on_battery_and_normal_when_plugged_in() {
        let rates = [48, 60, 119];
        assert_eq!(target_rate(&rates, 119, false), Some(60), "on battery: about 60 Hz");
        assert_eq!(target_rate(&rates, 119, true), Some(119), "plugged in: the rate from before");
        assert_eq!(target_rate(&[119], 119, false), None, "nothing at or under 60");
    }

    #[test]
    fn pick_rate_takes_highest_at_or_under_target() {
        assert_eq!(pick_rate(&[48, 59, 60, 119], 60), Some(60));
        assert_eq!(pick_rate(&[59, 119], 60), Some(59));
        assert_eq!(pick_rate(&[120, 144], 60), None);
    }

    /// Changes this machine's settings for a moment and puts them back. Run on AC:
    /// `cargo test engage_then_restore -- --ignored`
    #[test]
    #[ignore]
    fn engage_then_restore_round_trip() {
        let hz = || builtin_screen().and_then(|d| current_mode(&d)).map(|m| m.dmDisplayFrequency);
        let s = snapshot();
        assert!(s.refresh_hz.is_some(), "no built-in screen with a rate at or under 60 Hz");
        assert!(force(&s, false));
        assert_eq!(snapshot().threshold, 100);
        assert!(hz().unwrap() <= TARGET_HZ);
        assert!(restore(&s));
        assert_eq!(snapshot().threshold, s.threshold);
        assert_eq!(hz(), s.refresh_hz);
    }
}
