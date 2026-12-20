//! Owner-drawn Fluent tray menu (DESIGN.md §2).

use crate::schedule::Theme;
use crate::settings::Mode;
use chrono::{Duration, NaiveTime};
use std::cell::RefCell;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_SELECTED, ODT_MENU};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCSTR, PCWSTR, w};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Toggle,
    ModeSun,
    ModeSchedule,
    ModeManual,
    Wallpaper,
    Rainmeter,
    Settings,
    Exit,
    LightAt(usize),
    DarkAt(usize),
    OnTheGo,
    LightCharging,
    DarkSaver,
}

const LIGHT_BASE: usize = 100;
const DARK_BASE: usize = 200;

impl Cmd {
    pub fn id(self) -> usize {
        match self {
            Cmd::Toggle => 1,
            Cmd::ModeSun => 2,
            Cmd::ModeSchedule => 3,
            Cmd::ModeManual => 4,
            Cmd::Wallpaper => 5,
            Cmd::Rainmeter => 6,
            Cmd::Settings => 7,
            Cmd::Exit => 8,
            Cmd::OnTheGo => 9,
            Cmd::LightCharging => 10,
            Cmd::DarkSaver => 11,
            Cmd::LightAt(i) => LIGHT_BASE + i,
            Cmd::DarkAt(i) => DARK_BASE + i,
        }
    }
    pub fn from_id(id: usize) -> Option<Cmd> {
        Some(match id {
            1 => Cmd::Toggle,
            2 => Cmd::ModeSun,
            3 => Cmd::ModeSchedule,
            4 => Cmd::ModeManual,
            5 => Cmd::Wallpaper,
            6 => Cmd::Rainmeter,
            7 => Cmd::Settings,
            8 => Cmd::Exit,
            9 => Cmd::OnTheGo,
            10 => Cmd::LightCharging,
            11 => Cmd::DarkSaver,
            i if (LIGHT_BASE..LIGHT_BASE + light_steps().len()).contains(&i) => Cmd::LightAt(i - LIGHT_BASE),
            i if (DARK_BASE..DARK_BASE + dark_steps().len()).contains(&i) => Cmd::DarkAt(i - DARK_BASE),
            _ => return None,
        })
    }
}

fn steps(from: NaiveTime, count: i64) -> Vec<NaiveTime> {
    (0..count).map(|k| from + Duration::minutes(30 * k)).collect()
}

/// 05:00..=11:00 in 30-minute steps.
pub fn light_steps() -> Vec<NaiveTime> {
    steps(NaiveTime::from_hms_opt(5, 0, 0).unwrap(), 13)
}

/// 16:00..=23:30 in 30-minute steps.
pub fn dark_steps() -> Vec<NaiveTime> {
    steps(NaiveTime::from_hms_opt(16, 0, 0).unwrap(), 16)
}

/// What the menu shows; built by the tray from its state, so the menu loop runs without the state borrowed.
pub struct Model {
    pub theme: Theme,
    pub mode: Mode,
    pub light_at: NaiveTime,
    pub dark_at: NaiveTime,
    pub sun: Option<SunInfo>,
    pub sun_needs_location: bool,
    pub wallpaper: bool,
    /// `None` hides the row.
    pub rainmeter: Option<bool>,
    pub hotkey_hint: Option<String>,
    pub on_the_go: bool,
    pub light_charging: bool,
    pub dark_saver: bool,
}

pub enum SunInfo {
    Times(NaiveTime, NaiveTime),
    AllDay(Theme),
}

// Segoe Fluent Icons code points.
const G_SUN: u16 = 0xE706;
const G_MOON: u16 = 0xE708;
const G_MODE: u16 = 0xE823;
const G_PHOTO: u16 = 0xE91B;
const G_GRID: u16 = 0xE8A9;
const G_GEAR: u16 = 0xE713;
const G_POWER: u16 = 0xE7E8;
const G_CAR: u16 = 0xE804;
const G_PLUG: u16 = 0xE945;
const G_BATTERY: u16 = 0xE83F;
const G_CHECK: u16 = 0xE73E;
const G_CHEVRON: u16 = 0xE76C;

enum Right {
    None,
    Text(Vec<u16>),
    Chevron,
    Check,
}

struct Row {
    glyph: Option<u16>,
    dot: bool,
    label: Vec<u16>,
    right: Right,
    sep: bool,
}

impl Row {
    fn new(glyph: Option<u16>, label: &str, right: Right) -> Row {
        Row { glyph, dot: false, label: label.encode_utf16().collect(), right, sep: false }
    }
    fn sep() -> Row {
        Row { glyph: None, dot: false, label: Vec::new(), right: Right::None, sep: true }
    }
}

struct Ctx {
    scale: f32,
    label: HFONT,
    small: HFONT,
    glyph: HFONT,
    glyph_small: HFONT,
    bg: COLORREF,
    text: COLORREF,
    text2: COLORREF,
    hover: COLORREF,
    line: COLORREF,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

unsafe fn font(px: i32, face: PCWSTR) -> HFONT {
    unsafe {
        CreateFontW(
            -px, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, 0, face,
        )
    }
}

/// Dark or light frame for the system-drawn menu border (uxtheme ordinals 135/136, stable since 1809).
fn set_menu_theme(dark: bool) {
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let (Some(set_mode), Some(flush)) =
            (GetProcAddress(ux, PCSTR(135 as _)), GetProcAddress(ux, PCSTR(136 as _)))
        {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set_mode(if dark { 2 } else { 3 }); // ForceDark / ForceLight
            flush();
        }
    }
}

fn hhmm(t: NaiveTime) -> String {
    t.format("%H:%M").to_string()
}

/// Shows the menu at the cursor and returns the picked command.
pub fn show(m: &Model, hwnd: HWND) -> Option<Cmd> {
    let dark = m.theme == Theme::Dark;
    set_menu_theme(dark);
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let s = |v: f32| (v * scale).round() as i32;
    let ctx = unsafe {
        Ctx {
            scale,
            label: font(s(14.0), w!("Segoe UI Variable Text")),
            small: font(s(12.0), w!("Segoe UI Variable Text")),
            glyph: font(s(16.0), w!("Segoe Fluent Icons")),
            glyph_small: font(s(12.0), w!("Segoe Fluent Icons")),
            bg: if dark { rgb(0x2C, 0x2C, 0x2C) } else { rgb(0xF9, 0xF9, 0xF9) },
            text: if dark { rgb(0xFF, 0xFF, 0xFF) } else { rgb(0x1B, 0x1B, 0x1B) },
            text2: if dark { rgb(0xC5, 0xC5, 0xC5) } else { rgb(0x5D, 0x5D, 0x5D) },
            hover: if dark { rgb(0x38, 0x38, 0x38) } else { rgb(0xEA, 0xEA, 0xEA) },
            line: if dark { rgb(0x3D, 0x3D, 0x3D) } else { rgb(0xE5, 0xE5, 0xE5) },
        }
    };
    let bg = ctx.bg;
    let fonts = [ctx.label, ctx.small, ctx.glyph, ctx.glyph_small];
    CTX.with(|c| *c.borrow_mut() = Some(ctx));

    // Rows must outlive the menu loop: items point at them through itemData.
    let mut rows: Vec<Box<Row>> = Vec::new();
    let mut add = |menu: HMENU, row: Row, id: usize, popup: Option<HMENU>, disabled: bool| {
        let mut flags = MF_OWNERDRAW;
        if popup.is_some() {
            flags |= MF_POPUP;
        }
        if disabled || row.sep {
            flags |= MF_DISABLED;
        }
        let b = Box::new(row);
        let data = PCWSTR(&*b as *const Row as *const u16);
        rows.push(b);
        unsafe {
            let _ = AppendMenuW(menu, flags, popup.map_or(id, |p| p.0 as usize), data);
        }
    };

    let cmd = unsafe {
        let root = CreatePopupMenu().ok()?;
        let (target, glyph) = if dark { ("Switch to light", G_SUN) } else { ("Switch to dark", G_MOON) };
        let hint = m.hotkey_hint.as_ref().map_or(Right::None, |h| Right::Text(h.encode_utf16().collect()));
        add(root, Row::new(Some(glyph), target, hint), Cmd::Toggle.id(), None, false);
        let check = |on: bool| if on { Right::Check } else { Right::None };
        add(root, Row::new(Some(G_CAR), "On the go", check(m.on_the_go)), Cmd::OnTheGo.id(), None, false);
        add(root, Row::sep(), 0, None, true);

        let mode_menu = CreatePopupMenu().ok()?;
        for (mode, label, cmd) in [
            (Mode::Sun, "Sunset to sunrise", Cmd::ModeSun),
            (Mode::Schedule, "Custom schedule", Cmd::ModeSchedule),
            (Mode::Manual, "Manual only", Cmd::ModeManual),
        ] {
            let mut row = Row::new(None, label, Right::None);
            row.dot = m.mode == mode;
            add(mode_menu, row, cmd.id(), None, false);
        }
        add(root, Row::new(Some(G_MODE), "Mode", Right::Chevron), 0, Some(mode_menu), false);

        match m.mode {
            Mode::Schedule => {
                for (glyph, label, at, steps, mk) in [
                    (G_SUN, "Light at", m.light_at, light_steps(), Cmd::LightAt as fn(usize) -> Cmd),
                    (G_MOON, "Dark at", m.dark_at, dark_steps(), Cmd::DarkAt as fn(usize) -> Cmd),
                ] {
                    let sub = CreatePopupMenu().ok()?;
                    for (i, step) in steps.iter().enumerate() {
                        let mut row = Row::new(None, &hhmm(*step), Right::None);
                        row.dot = *step == at;
                        add(sub, row, mk(i).id(), None, false);
                    }
                    let text = format!("{label} {}", hhmm(at));
                    add(root, Row::new(Some(glyph), &text, Right::Chevron), 0, Some(sub), false);
                }
            }
            Mode::Sun => match &m.sun {
                Some(SunInfo::Times(rise, set)) => {
                    add(root, Row::new(Some(G_SUN), &format!("Light at {} \u{b7} sunrise", hhmm(*rise)), Right::None), 0, None, true);
                    add(root, Row::new(Some(G_MOON), &format!("Dark at {} \u{b7} sunset", hhmm(*set)), Right::None), 0, None, true);
                }
                Some(SunInfo::AllDay(t)) => {
                    let (g, text) = if *t == Theme::Light { (G_SUN, "Light all day") } else { (G_MOON, "Dark all day") };
                    add(root, Row::new(Some(g), text, Right::None), 0, None, true);
                }
                None if m.sun_needs_location => {
                    add(root, Row::new(Some(G_SUN), "Set location\u{2026}", Right::None), Cmd::Settings.id(), None, false);
                }
                None => {}
            },
            Mode::Manual => {}
        }
        add(root, Row::new(Some(G_PLUG), "Light while charging", check(m.light_charging)), Cmd::LightCharging.id(), None, false);
        add(root, Row::new(Some(G_BATTERY), "Dark with Energy Saver", check(m.dark_saver)), Cmd::DarkSaver.id(), None, false);

        add(root, Row::sep(), 0, None, true);
        add(root, Row::new(Some(G_PHOTO), "Change wallpaper", check(m.wallpaper)), Cmd::Wallpaper.id(), None, false);
        if let Some(on) = m.rainmeter {
            add(root, Row::new(Some(G_GRID), "Switch Rainmeter", check(on)), Cmd::Rainmeter.id(), None, false);
        }
        add(root, Row::new(Some(G_GEAR), "Settings", Right::None), Cmd::Settings.id(), None, false);
        add(root, Row::new(Some(G_POWER), "Exit", Right::None), Cmd::Exit.id(), None, false);

        let brush = CreateSolidBrush(bg);
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS,
            hbrBack: brush,
            ..Default::default()
        };
        let _ = SetMenuInfo(root, &info);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenuEx(root, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None).0;
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(root); // destroys submenus too
        let _ = DeleteObject(brush.into());
        id
    };

    CTX.with(|c| *c.borrow_mut() = None);
    for f in fonts {
        unsafe {
            let _ = DeleteObject(f.into());
        }
    }
    drop(rows);
    Cmd::from_id(cmd as usize)
}

fn text_width(dc: HDC, font: HFONT, text: &[u16]) -> i32 {
    let mut size = SIZE::default();
    unsafe {
        let old = SelectObject(dc, font.into());
        let _ = GetTextExtentPoint32W(dc, text, &mut size);
        SelectObject(dc, old);
    }
    size.cx
}

/// WM_MEASUREITEM for menu items.
pub fn measure(mis: &mut MEASUREITEMSTRUCT) {
    if mis.CtlType != ODT_MENU || mis.itemData == 0 {
        return;
    }
    let row = unsafe { &*(mis.itemData as *const Row) };
    CTX.with(|c| {
        let Some(ctx) = c.borrow().as_ref().map(|x| (x.scale, x.label, x.small)) else { return };
        let (scale, label_font, small_font) = ctx;
        let s = |v: f32| (v * scale).round() as i32;
        if row.sep {
            mis.itemHeight = s(9.0) as u32;
            mis.itemWidth = 0;
            return;
        }
        unsafe {
            let dc = GetDC(None);
            let label = text_width(dc, label_font, &row.label);
            let right = match &row.right {
                Right::Text(t) => text_width(dc, small_font, t) + s(24.0),
                Right::Chevron | Right::Check => s(36.0),
                Right::None => 0,
            };
            ReleaseDC(None, dc);
            let width = (s(48.0) + label + right + s(24.0)).max(s(260.0));
            // Windows adds the check-mark width to owner-drawn items; take it back off.
            let check = GetSystemMetrics(SM_CXMENUCHECK) - 1;
            mis.itemWidth = (width - check).max(0) as u32;
            mis.itemHeight = s(36.0) as u32;
        }
    });
}

/// WM_DRAWITEM for menu items.
pub fn draw(dis: &DRAWITEMSTRUCT) {
    if dis.CtlType != ODT_MENU || dis.itemData == 0 {
        return;
    }
    let row = unsafe { &*(dis.itemData as *const Row) };
    CTX.with(|c| {
        let guard = c.borrow();
        let Some(ctx) = guard.as_ref() else { return };
        let s = |v: f32| (v * ctx.scale).round() as i32;
        let dc = dis.hDC;
        let rc = dis.rcItem;
        unsafe {
            let bg = CreateSolidBrush(ctx.bg);
            FillRect(dc, &rc, bg);
            let _ = DeleteObject(bg.into());
            if row.sep {
                let mid = (rc.top + rc.bottom) / 2;
                let line = CreateSolidBrush(ctx.line);
                FillRect(dc, &RECT { left: rc.left, top: mid, right: rc.right, bottom: mid + 1 }, line);
                let _ = DeleteObject(line.into());
                let _ = ExcludeClipRect(dc, rc.left, rc.top, rc.right, rc.bottom);
                return;
            }
            let disabled = dis.itemState.0 & ODS_DISABLED.0 != 0;
            if dis.itemState.0 & ODS_SELECTED.0 != 0 && !disabled {
                let brush = CreateSolidBrush(ctx.hover);
                let old_b = SelectObject(dc, brush.into());
                let old_p = SelectObject(dc, GetStockObject(NULL_PEN));
                let r = s(4.0);
                let _ = RoundRect(dc, rc.left + s(4.0), rc.top + s(2.0), rc.right - s(4.0), rc.bottom - s(2.0), r * 2, r * 2);
                SelectObject(dc, old_p);
                SelectObject(dc, old_b);
                let _ = DeleteObject(brush.into());
            }
            SetBkMode(dc, TRANSPARENT);
            let main = if disabled { ctx.text2 } else { ctx.text };
            SetTextColor(dc, main);
            let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
            if let Some(g) = row.glyph {
                let old = SelectObject(dc, ctx.glyph.into());
                let mut r = RECT { left: rc.left + s(16.0), right: rc.left + s(32.0), ..rc };
                DrawTextW(dc, &mut [g], &mut r, flags | DT_CENTER | DT_NOCLIP);
                SelectObject(dc, old);
            }
            if row.dot {
                let brush = CreateSolidBrush(main);
                let old_b = SelectObject(dc, brush.into());
                let old_p = SelectObject(dc, GetStockObject(NULL_PEN));
                let (cx, cy, d) = (rc.left + s(24.0), (rc.top + rc.bottom) / 2, s(3.0));
                let _ = Ellipse(dc, cx - d, cy - d, cx + d + 1, cy + d + 1);
                SelectObject(dc, old_p);
                SelectObject(dc, old_b);
                let _ = DeleteObject(brush.into());
            }
            let old = SelectObject(dc, ctx.label.into());
            let mut r = RECT { left: rc.left + s(48.0), right: rc.right - s(48.0), ..rc };
            let mut label = row.label.clone();
            DrawTextW(dc, &mut label, &mut r, flags | DT_LEFT | DT_END_ELLIPSIS);
            SelectObject(dc, old);
            SetTextColor(dc, ctx.text2);
            let mut r = RECT { right: rc.right - s(16.0), ..rc };
            match &row.right {
                Right::Text(t) => {
                    let old = SelectObject(dc, ctx.small.into());
                    DrawTextW(dc, &mut t.clone(), &mut r, flags | DT_RIGHT);
                    SelectObject(dc, old);
                }
                Right::Chevron | Right::Check => {
                    let g = if matches!(row.right, Right::Chevron) { G_CHEVRON } else { G_CHECK };
                    let old = SelectObject(dc, ctx.glyph_small.into());
                    DrawTextW(dc, &mut [g], &mut r, flags | DT_RIGHT);
                    SelectObject(dc, old);
                }
                Right::None => {}
            }
            // Stop Windows drawing its own submenu arrow over ours.
            let _ = ExcludeClipRect(dc, rc.left, rc.top, rc.right, rc.bottom);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn steps_ranges() {
        let l = light_steps();
        assert_eq!((l.len(), l[0], *l.last().unwrap()), (13, t(5, 0), t(11, 0)));
        let d = dark_steps();
        assert_eq!((d.len(), d[0], *d.last().unwrap()), (16, t(16, 0), t(23, 30)));
        assert_eq!(l[1], t(5, 30));
    }

    #[test]
    fn cmd_id_roundtrip() {
        let all = [
            Cmd::Toggle, Cmd::ModeSun, Cmd::ModeSchedule, Cmd::ModeManual, Cmd::Wallpaper, Cmd::Rainmeter,
            Cmd::Settings, Cmd::Exit, Cmd::LightAt(0), Cmd::LightAt(12), Cmd::DarkAt(0), Cmd::DarkAt(15),
            Cmd::OnTheGo, Cmd::LightCharging, Cmd::DarkSaver,
        ];
        for c in all {
            assert_ne!(c.id(), 0, "0 means 'menu dismissed'");
            assert_eq!(Cmd::from_id(c.id()), Some(c));
        }
        assert_eq!(Cmd::from_id(0), None);
        assert_eq!(Cmd::from_id(113), None); // past the light steps
    }
}
