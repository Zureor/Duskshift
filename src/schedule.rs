//! Pure schedule logic: which theme should be active at an instant, and when the next switch is.
//! No Win32 here, so everything is unit-tested.

use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveTime, TimeZone};
use sunrise::{Coordinates, SolarDay, SolarEvent};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn flip(self) -> Theme {
        match self {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rules {
    Schedule { light_at: NaiveTime, dark_at: NaiveTime },
    Sun { lat: f64, lon: f64, sunrise_offset_min: i32, sunset_offset_min: i32 },
}

#[derive(Debug)]
pub enum SunDay<Tz: TimeZone> {
    Normal { rise: DateTime<Tz>, set: DateTime<Tz> },
    PolarDay,
    PolarNight,
}

/// Sunrise and sunset falling on the given *local* date.
pub fn sun_day<Tz: TimeZone>(lat: f64, lon: f64, date: NaiveDate, tz: &Tz) -> SunDay<Tz> {
    let Some(coord) = Coordinates::new(lat, lon) else { return polar(lat, date) };
    // The crate's date is the UTC date of solar noon, so look one day either side
    // and keep the events whose local date is `date`.
    let find = |ev: SolarEvent| {
        [-1, 0, 1].into_iter().find_map(|k| {
            let utc = SolarDay::new(coord, date + Duration::days(k)).event_time(ev)?;
            let local = utc.with_timezone(tz);
            (local.date_naive() == date).then_some(local)
        })
    };
    match (find(SolarEvent::Sunrise), find(SolarEvent::Sunset)) {
        (Some(rise), Some(set)) if rise < set => SunDay::Normal { rise, set },
        _ => polar(lat, date),
    }
}

/// No usable sunrise/sunset: polar day if the sun is over the same hemisphere as `lat`.
fn polar<Tz: TimeZone>(lat: f64, date: NaiveDate) -> SunDay<Tz> {
    // ponytail: approximate solar declination (±1°), only used to pick day vs night.
    let doy = date.ordinal() as f64;
    let decl = 23.44 * (std::f64::consts::TAU / 365.0 * (284.0 + doy)).sin();
    if lat * decl > 0.0 { SunDay::PolarDay } else { SunDay::PolarNight }
}

/// Sunrise/sunset with offsets applied, or `None` if the day is all light or all dark.
fn shifted<Tz: TimeZone>(
    lat: f64, lon: f64, rise_off: i32, set_off: i32, date: NaiveDate, tz: &Tz,
) -> Result<(DateTime<Tz>, DateTime<Tz>), Theme> {
    match sun_day(lat, lon, date, tz) {
        SunDay::Normal { rise, set } => {
            let (r, s) = (rise + Duration::minutes(rise_off as i64), set + Duration::minutes(set_off as i64));
            if r < s { Ok((r, s)) } else { Err(Theme::Dark) }
        }
        SunDay::PolarDay => Err(Theme::Light),
        SunDay::PolarNight => Err(Theme::Dark),
    }
}

/// The power state the rules look at.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PowerInputs {
    pub on_ac: bool,
    pub energy_saver: bool,
    pub on_the_go: bool,
}

/// The theme the power rules demand, highest priority first: charging, On the go, Energy Saver.
/// `None` lets the schedule decide.
pub fn power_theme(light_when_charging: bool, dark_with_energy_saver: bool, p: PowerInputs) -> Option<Theme> {
    if light_when_charging && p.on_ac {
        Some(Theme::Light)
    } else if p.on_the_go || (dark_with_energy_saver && p.energy_saver) {
        Some(Theme::Dark)
    } else {
        None
    }
}

pub fn desired_theme<Tz: TimeZone>(rules: &Rules, now: &DateTime<Tz>) -> Theme {
    match *rules {
        Rules::Schedule { light_at, dark_at } => {
            let n = now.naive_local().time();
            let light = if light_at <= dark_at {
                light_at <= n && n < dark_at
            } else {
                n >= light_at || n < dark_at
            };
            if light { Theme::Light } else { Theme::Dark }
        }
        Rules::Sun { lat, lon, sunrise_offset_min, sunset_offset_min } => {
            let today = now.naive_local().date();
            match shifted(lat, lon, sunrise_offset_min, sunset_offset_min, today, &now.timezone()) {
                Ok((r, s)) if r <= *now && *now < s => Theme::Light,
                Ok(_) => Theme::Dark,
                Err(theme) => theme,
            }
        }
    }
}

/// The first instant strictly after `now` at which the desired theme may change.
pub fn next_switch<Tz: TimeZone>(rules: &Rules, now: &DateTime<Tz>) -> DateTime<Tz> {
    let tz = now.timezone();
    let today = now.naive_local().date();
    let mut cands = Vec::new();
    for k in 0..=2 {
        let date = today + Duration::days(k);
        match *rules {
            Rules::Schedule { light_at, dark_at } => {
                cands.push(local_instant(date, light_at, &tz));
                cands.push(local_instant(date, dark_at, &tz));
            }
            Rules::Sun { lat, lon, sunrise_offset_min, sunset_offset_min } => {
                match shifted(lat, lon, sunrise_offset_min, sunset_offset_min, date, &tz) {
                    Ok((r, s)) => cands.extend([r, s]),
                    // All-light/all-dark day: re-check at its start and end.
                    Err(_) => {
                        cands.push(local_instant(date, NaiveTime::MIN, &tz));
                        cands.push(local_instant(date + Duration::days(1), NaiveTime::MIN, &tz));
                    }
                }
            }
        }
    }
    cands.into_iter().filter(|c| c > now).min().unwrap_or_else(|| now.clone() + Duration::hours(24))
}

/// Local wall-clock time on a date, made DST-safe: a gap moves forward to the first valid minute,
/// an overlap takes the earlier instant.
pub fn local_instant<Tz: TimeZone>(date: NaiveDate, t: NaiveTime, tz: &Tz) -> DateTime<Tz> {
    let mut ndt = date.and_time(t);
    for _ in 0..=180 {
        match tz.from_local_datetime(&ndt) {
            LocalResult::Single(x) | LocalResult::Ambiguous(x, _) => return x,
            LocalResult::None => ndt += Duration::minutes(1),
        }
    }
    tz.from_utc_datetime(&date.and_time(t)) // unreachable in real zones
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, FixedOffset, Utc};
    use chrono_tz::Europe::{London, Oslo};

    #[test]
    fn power_rule_order() {
        let p = |on_ac, energy_saver, on_the_go| PowerInputs { on_ac, energy_saver, on_the_go };
        assert_eq!(power_theme(true, true, p(true, true, true)), Some(Theme::Light));
        assert_eq!(power_theme(false, true, p(true, true, true)), Some(Theme::Dark));
        assert_eq!(power_theme(true, true, p(false, true, false)), Some(Theme::Dark));
        assert_eq!(power_theme(true, false, p(false, true, false)), None);
        assert_eq!(power_theme(false, false, p(false, false, true)), Some(Theme::Dark));
        assert_eq!(power_theme(true, true, p(false, false, false)), None);
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }
    fn d(y: i32, mo: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, mo, day).unwrap()
    }
    fn dhaka() -> FixedOffset {
        FixedOffset::east_opt(6 * 3600).unwrap()
    }
    fn at<Tz: TimeZone>(tz: &Tz, date: NaiveDate, h: u32, m: u32) -> DateTime<Tz> {
        tz.from_local_datetime(&date.and_time(t(h, m))).single().unwrap()
    }
    fn sched(l: NaiveTime, k: NaiveTime) -> Rules {
        Rules::Schedule { light_at: l, dark_at: k }
    }

    #[test]
    fn theme_flip() {
        assert_eq!(Theme::Light.flip(), Theme::Dark);
        assert_eq!(Theme::Dark.flip(), Theme::Light);
    }

    #[test]
    fn schedule_basic() {
        let r = sched(t(7, 0), t(19, 0));
        let tz = dhaka();
        let day = d(2026, 6, 1);
        assert_eq!(desired_theme(&r, &at(&tz, day, 6, 59)), Theme::Dark);
        assert_eq!(desired_theme(&r, &at(&tz, day, 7, 0)), Theme::Light);
        assert_eq!(desired_theme(&r, &at(&tz, day, 18, 59)), Theme::Light);
        assert_eq!(desired_theme(&r, &at(&tz, day, 19, 0)), Theme::Dark);
        assert_eq!(next_switch(&r, &at(&tz, day, 12, 0)), at(&tz, day, 19, 0));
        assert_eq!(next_switch(&r, &at(&tz, day, 20, 0)), at(&tz, d(2026, 6, 2), 7, 0));
    }

    #[test]
    fn schedule_wraps_midnight() {
        let r = sched(t(22, 0), t(6, 0));
        let tz = dhaka();
        let day = d(2026, 6, 1);
        assert_eq!(desired_theme(&r, &at(&tz, day, 23, 0)), Theme::Light);
        assert_eq!(desired_theme(&r, &at(&tz, day, 3, 0)), Theme::Light);
        assert_eq!(desired_theme(&r, &at(&tz, day, 12, 0)), Theme::Dark);
        assert_eq!(next_switch(&r, &at(&tz, day, 12, 0)), at(&tz, day, 22, 0));
        assert_eq!(next_switch(&r, &at(&tz, day, 23, 0)), at(&tz, d(2026, 6, 2), 6, 0));
    }

    #[test]
    fn desired_theme_any_instant_after_gap() {
        // Laptop slept from 18:00 to 21:00: result depends only on `now`.
        let r = sched(t(7, 0), t(19, 0));
        let tz = dhaka();
        let day = d(2026, 6, 1);
        assert_eq!(desired_theme(&r, &at(&tz, day, 18, 0)), Theme::Light);
        assert_eq!(desired_theme(&r, &at(&tz, day, 21, 0)), Theme::Dark);
    }

    #[test]
    fn next_switch_is_strictly_after_now() {
        let r = sched(t(7, 0), t(19, 0));
        let tz = dhaka();
        let day = d(2026, 6, 1);
        assert_eq!(next_switch(&r, &at(&tz, day, 7, 0)), at(&tz, day, 19, 0));
    }

    #[test]
    fn dst_gap_and_overlap() {
        // Spring forward: 01:30 doesn't exist on 2026-03-29 -> first valid minute, 02:00 BST = 01:00 UTC.
        let gap = local_instant(d(2026, 3, 29), t(1, 30), &London);
        assert_eq!(gap.with_timezone(&Utc), Utc.with_ymd_and_hms(2026, 3, 29, 1, 0, 0).unwrap());
        // Fall back: 01:30 happens twice on 2026-10-25 -> earlier one, 00:30 UTC.
        let overlap = local_instant(d(2026, 10, 25), t(1, 30), &London);
        assert_eq!(overlap.with_timezone(&Utc), Utc.with_ymd_and_hms(2026, 10, 25, 0, 30, 0).unwrap());
    }

    // Reference: Greenwich, 2026-03-20 (equinox). Solar noon ~12:07 UTC (equation of time ~ -7.5 min),
    // day length ~12h11m with refraction -> sunrise ~06:02 UTC, sunset ~18:13 UTC.
    // Tolerance 3 min: catches timezone/date mistakes, not sub-minute astronomy.
    #[test]
    fn sun_normal_day() {
        match sun_day(51.4769, 0.0, d(2026, 3, 20), &Utc) {
            SunDay::Normal { rise, set } => {
                let er = Utc.with_ymd_and_hms(2026, 3, 20, 6, 2, 0).unwrap();
                let es = Utc.with_ymd_and_hms(2026, 3, 20, 18, 13, 0).unwrap();
                assert!((rise - er).num_minutes().abs() <= 3, "rise {rise}");
                assert!((set - es).num_minutes().abs() <= 3, "set {set}");
            }
            other => panic!("expected normal day, got {other:?}"),
        }
    }

    #[test]
    fn sun_normal_day_far_from_utc() {
        // Dhaka, local date must give local-date events (rise in the morning, set in the evening).
        let tz = dhaka();
        match sun_day(23.81, 90.41, d(2026, 6, 21), &tz) {
            SunDay::Normal { rise, set } => {
                assert_eq!(rise.date_naive(), d(2026, 6, 21));
                assert_eq!(set.date_naive(), d(2026, 6, 21));
                assert!(rise.time() > t(4, 30) && rise.time() < t(6, 0), "rise {rise}");
                assert!(set.time() > t(18, 0) && set.time() < t(19, 30), "set {set}");
            }
            other => panic!("expected normal day, got {other:?}"),
        }
    }

    #[test]
    fn sun_polar() {
        let (lat, lon) = (69.65, 18.96);
        assert!(matches!(sun_day(lat, lon, d(2026, 12, 21), &Oslo), SunDay::PolarNight));
        assert!(matches!(sun_day(lat, lon, d(2026, 6, 21), &Oslo), SunDay::PolarDay));
        let r = Rules::Sun { lat, lon, sunrise_offset_min: 0, sunset_offset_min: 0 };
        assert_eq!(desired_theme(&r, &at(&Oslo, d(2026, 12, 21), 12, 0)), Theme::Dark);
        assert_eq!(desired_theme(&r, &at(&Oslo, d(2026, 6, 21), 12, 0)), Theme::Light);
        assert_eq!(next_switch(&r, &at(&Oslo, d(2026, 12, 21), 12, 0)), at(&Oslo, d(2026, 12, 22), 0, 0));
    }

    #[test]
    fn sun_offsets() {
        let r = Rules::Sun { lat: 51.4769, lon: 0.0, sunrise_offset_min: 0, sunset_offset_min: -30 };
        let SunDay::Normal { set, .. } = sun_day(51.4769, 0.0, d(2026, 3, 20), &Utc) else { panic!() };
        assert_eq!(desired_theme(&r, &(set - Duration::minutes(20))), Theme::Dark);
        assert_eq!(desired_theme(&r, &(set - Duration::minutes(40))), Theme::Light);
        // Next switch from just before the shifted sunset is the shifted sunset.
        assert_eq!(next_switch(&r, &(set - Duration::minutes(40))), set - Duration::minutes(30));
    }
}
