//! Update check: reads the latest GitHub release, decides what to offer, and shows a native dialog.

use crate::settings;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, SW_SHOWNORMAL, SendMessageW};
use windows::core::{HRESULT, HSTRING, PCWSTR, w};

const API: &str = "https://api.github.com/repos/Zureor/Duskshift/releases/latest";
const UNINSTALL_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{6C2B1E0A-5D7F-4E2B-9A61-3F0D8C4B7E15}_is1");
const MAIN: i32 = 100;
const LATER: i32 = 101;
const SKIP: i32 = 102;
const DONE: i32 = 103;

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release's web page.
    pub page: String,
    /// The setup file, if the release has one.
    pub setup: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub url: String,
    pub size: u64,
}

#[derive(Debug, PartialEq)]
pub enum Offer {
    None,
    /// Installed copy: download and run the setup.
    Install(Release),
    /// Portable copy: open the release page.
    Page(Release),
}

/// Parses GitHub's `releases/latest` JSON.
pub fn parse_release(json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
    let page = v["html_url"].as_str()?.to_string();
    let name = format!("DuskShift-Setup-{version}.exe");
    let setup = v["assets"].as_array().and_then(|a| {
        a.iter().find(|x| x["name"] == name.as_str()).and_then(|x| {
            Some(Asset { url: x["browser_download_url"].as_str()?.to_string(), size: x["size"].as_u64()? })
        })
    });
    Some(Release { version, page, setup })
}

fn triple(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    let t = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(t)
}

/// `remote` is a later `major.minor.patch` than `local`; anything unparseable is not newer.
pub fn newer(remote: &str, local: &str) -> bool {
    matches!((triple(remote), triple(local)), (Some(r), Some(l)) if r > l)
}

pub fn offer(rel: Option<Release>, local: &str, skipped: Option<&str>, manual: bool, installed: bool) -> Offer {
    let Some(rel) = rel else { return Offer::None };
    if !newer(&rel.version, local) || (!manual && skipped == Some(rel.version.as_str())) {
        return Offer::None;
    }
    match (installed, rel.setup.is_some()) {
        (false, _) => Offer::Page(rel),
        (true, true) => Offer::Install(rel),
        (true, false) => Offer::None,
    }
}

/// `https://host/path` -> (host, path). Anything that isn't https is refused.
fn split_https(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    (!host.is_empty()).then_some((host, if path.is_empty() { "/" } else { path }))
}

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { let _ = WinHttpCloseHandle(self.0); }
        }
    }
}

/// GETs an https URL and hands each chunk of the body to `sink`; `sink` returns false to stop.
/// True only if the server answered 200 and the whole body was read.
fn get_with(url: &str, mut sink: impl FnMut(&[u8]) -> bool) -> bool {
    let Some((host, path)) = split_https(url) else { return false };
    let agent = HSTRING::from(format!("DuskShift/{}", env!("CARGO_PKG_VERSION")));
    unsafe {
        let session = Handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() || WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).is_err() {
            return false;
        }
        let connect = Handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0));
        if connect.0.is_null() {
            return false;
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null()
            || WinHttpSendRequest(request.0, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()).is_err()
        {
            return false;
        }
        let (mut status, mut len) = (0u32, 4u32);
        if WinHttpQueryHeaders(
            request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut status as *mut u32 as _), &mut len, std::ptr::null_mut(),
        ).is_err() || status != 200
        {
            return false;
        }
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read).is_err() {
                return false;
            }
            if read == 0 {
                return true;
            }
            if !sink(&buf[..read as usize]) {
                return false;
            }
        }
    }
}

fn get(url: &str) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    get_with(url, |chunk| {
        body.extend_from_slice(chunk);
        body.len() < 4 * 1024 * 1024 // a release JSON is a few KB; refuse anything absurd
    })
    .then_some(body)
}

/// Downloads to `dest`, counting bytes into `got`. Deletes `dest` and returns false on any error,
/// on `cancel`, or if the size isn't exactly `size`.
fn download(url: &str, size: u64, dest: &std::path::Path, got: &AtomicU64, cancel: &AtomicBool) -> bool {
    use std::io::Write;
    let ok = std::fs::File::create(dest).is_ok_and(|mut f| {
        get_with(url, |chunk| {
            let n = got.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64;
            !cancel.load(Ordering::Relaxed) && n <= size && f.write_all(chunk).is_ok()
        }) && got.load(Ordering::Relaxed) == size
            && f.sync_all().is_ok()
    });
    if !ok {
        let _ = std::fs::remove_file(dest);
    }
    ok
}

/// True when this exe runs from the folder the installer recorded.
fn installed() -> bool {
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, UNINSTALL_KEY, w!("InstallLocation"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len))
    };
    if r.is_err() {
        return false;
    }
    let loc = String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]);
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) else { return false };
    same_dir(&loc, &dir.to_string_lossy())
}

fn same_dir(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

fn open(url: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
}

/// Shared with the dialog callback through `lpCallbackData`.
struct Ctx {
    page: String,
    size: u64,
    got: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM, data: isize) -> HRESULT {
    let ctx = unsafe { &*(data as *const Ctx) };
    match TASKDIALOG_NOTIFICATIONS(msg as i32) {
        TDN_HYPERLINK_CLICKED => open(&ctx.page),
        TDN_CREATED if ctx.size > 0 => unsafe {
            SendMessageW(hwnd, TDM_SET_PROGRESS_BAR_RANGE.0 as u32, None, Some(LPARAM(1000 << 16)));
        },
        TDN_TIMER if ctx.size > 0 => unsafe {
            let pos = ctx.got.load(Ordering::Relaxed).min(ctx.size) * 1000 / ctx.size;
            SendMessageW(hwnd, TDM_SET_PROGRESS_BAR_POS.0 as u32, Some(WPARAM(pos as usize)), None);
            if ctx.done.load(Ordering::Relaxed) {
                SendMessageW(hwnd, TDM_CLICK_BUTTON.0 as u32, Some(WPARAM(DONE as usize)), None);
            }
        },
        _ => {}
    }
    S_OK
}

/// Shows a task dialog and returns the id of the button pressed (IDCANCEL if closed).
fn dialog(main: &str, content: &str, buttons: &[(i32, &str)], ctx: &Ctx, progress: bool) -> i32 {
    let main = HSTRING::from(main);
    let content = HSTRING::from(content);
    let labels: Vec<HSTRING> = buttons.iter().map(|b| HSTRING::from(b.1)).collect();
    let btns: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(&labels)
        .map(|(b, l)| TASKDIALOG_BUTTON { nButtonID: b.0, pszButtonText: PCWSTR(l.as_ptr()) })
        .collect();
    let footer = HSTRING::from(if ctx.page.is_empty() { String::new() } else { "<a href=\"x\">See what's new</a>".to_string() });
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_ENABLE_HYPERLINKS;
    if progress {
        flags |= TDF_SHOW_PROGRESS_BAR | TDF_CALLBACK_TIMER;
    }
    let cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: flags,
        dwCommonButtons: if progress { TDCBF_CANCEL_BUTTON } else { TASKDIALOG_COMMON_BUTTON_FLAGS(0) },
        pszWindowTitle: w!("DuskShift"),
        Anonymous1: TASKDIALOGCONFIG_0 { pszMainIcon: TD_INFORMATION_ICON },
        pszMainInstruction: PCWSTR(main.as_ptr()),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: btns.len() as u32,
        pButtons: btns.as_ptr(),
        nDefaultButton: buttons.first().map_or(0, |b| b.0),
        pszFooter: PCWSTR(footer.as_ptr()),
        pfCallback: Some(callback),
        lpCallbackData: ctx as *const Ctx as isize,
        ..Default::default()
    };
    let mut pressed = IDCANCEL.0;
    let _ = unsafe { TaskDialogIndirect(&cfg, Some(&mut pressed), None, None) };
    pressed
}

/// Runs one check, blocking (call it on its own thread). `manual` comes from the tray menu: it
/// reports errors and "up to date", and still offers a skipped version.
pub fn check(manual: bool) {
    let path = settings::default_path();
    let (loaded, _) = settings::load(&path);
    let local = env!("CARGO_PKG_VERSION");
    let fetched = get(API).and_then(|b| parse_release(&String::from_utf8_lossy(&b)));
    let failed = fetched.is_none();
    let none = Ctx { page: String::new(), size: 0, got: Default::default(), done: Default::default() };
    let rel = match offer(fetched, local, loaded.updates.skipped.as_deref(), manual, installed()) {
        Offer::None if manual && failed => {
            dialog("Couldn't check for updates", "Check your internet connection and try again.", &[(LATER, "OK")], &none, false);
            return;
        }
        Offer::None if manual => {
            dialog(&format!("DuskShift is up to date ({local})"), "", &[(LATER, "OK")], &none, false);
            return;
        }
        Offer::None => return,
        o => o,
    };
    let (Offer::Install(r) | Offer::Page(r)) = &rel else { return };
    let ctx = Ctx { page: r.page.clone(), ..none };
    let first = if matches!(rel, Offer::Install(_)) { "Update now" } else { "Open download page" };
    let pressed = dialog(
        &format!("DuskShift {} is available", r.version),
        &format!("You have {local}."),
        &[(MAIN, first), (LATER, "Later"), (SKIP, "Skip this version")],
        &ctx,
        false,
    );
    match (pressed, &rel) {
        (SKIP, _) => {
            let v = r.version.clone();
            let _ = settings::edit(&path, &loaded, |s| s.updates.skipped = Some(v));
        }
        (MAIN, Offer::Page(r)) => open(&r.page),
        (MAIN, Offer::Install(r)) => install(r),
        _ => {}
    }
}

/// Downloads the setup with a progress dialog, then runs it silently. The installer stops this
/// app, replaces the exe and starts the new one; settings in %APPDATA% are not touched.
fn install(r: &Release) {
    let Some(setup) = &r.setup else { return };
    let dest = std::env::temp_dir().join(format!("DuskShift-Setup-{}.exe", r.version));
    let ctx = Ctx { page: r.page.clone(), size: setup.size, got: Default::default(), done: Default::default() };
    let cancel = Arc::new(AtomicBool::new(false));
    let worker = {
        let (url, size, dest, got, done, cancel) =
            (setup.url.clone(), setup.size, dest.clone(), ctx.got.clone(), ctx.done.clone(), cancel.clone());
        std::thread::spawn(move || {
            let ok = download(&url, size, &dest, &got, &cancel);
            done.store(true, Ordering::Relaxed);
            ok
        })
    };
    let pressed = dialog(&format!("Downloading DuskShift {}", r.version), "", &[], &ctx, true);
    if pressed != DONE {
        cancel.store(true, Ordering::Relaxed);
    }
    let ok = worker.join().unwrap_or(false);
    if pressed != DONE {
        let _ = std::fs::remove_file(&dest);
        return;
    }
    if !ok {
        let none = Ctx { size: 0, ..ctx };
        dialog("Download failed", "Try again later, or get the setup from the release page.", &[(LATER, "OK")], &none, false);
        return;
    }
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(dest.as_os_str()), w!("/SILENT /SUPPRESSMSGBOXES /NORESTART"), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_https_only_accepts_https() {
        assert_eq!(split_https("https://api.github.com/repos/x"), Some(("api.github.com", "/repos/x")));
        assert_eq!(split_https("https://host"), Some(("host", "/")));
        assert_eq!(split_https("http://host/x"), None);
        assert_eq!(split_https("https:///x"), None);
    }

    #[test]
    fn same_dir_ignores_case_and_trailing_slash() {
        assert!(same_dir("C:\\Users\\a\\AppData\\Local\\Programs\\DuskShift\\", "c:\\users\\a\\appdata\\local\\programs\\duskshift"));
        assert!(!same_dir("C:\\DuskShift", "C:\\Downloads"));
    }

    #[test]
    #[ignore = "network: hits the real GitHub API"]
    fn fetches_latest_release() {
        let r = parse_release(&String::from_utf8(get(API).unwrap()).unwrap()).unwrap();
        assert!(newer(&r.version, "0.0.1"), "{}", r.version);
        assert!(r.setup.is_some_and(|a| a.size > 0 && a.url.starts_with("https://")));
    }

    #[test]
    fn newer_compares_numbers() {
        assert!(newer("2.10.0", "2.9.0"));
        assert!(!newer("2.1.1", "2.1.1"));
        assert!(!newer("2.1.0", "2.1.1"));
        assert!(!newer("x", "2.1.1"));
        assert!(!newer("3.0", "2.1.1"));
    }

    const JSON: &str = r#"{"tag_name":"v2.2.0","html_url":"https://github.com/Zureor/Duskshift/releases/tag/v2.2.0",
        "assets":[{"name":"duskshift.exe","browser_download_url":"https://x/duskshift.exe","size":9},
                  {"name":"DuskShift-Setup-2.2.0.exe","browser_download_url":"https://x/setup.exe","size":1234}]}"#;

    #[test]
    fn parse_release_picks_the_setup_asset() {
        let r = parse_release(JSON).unwrap();
        assert_eq!(r.version, "2.2.0");
        assert_eq!(r.page, "https://github.com/Zureor/Duskshift/releases/tag/v2.2.0");
        assert_eq!(r.setup, Some(Asset { url: "https://x/setup.exe".into(), size: 1234 }));
        let bare = parse_release(r#"{"tag_name":"v2.2.0","html_url":"p","assets":[]}"#).unwrap();
        assert_eq!(bare.setup, None);
        assert_eq!(parse_release("not json"), None);
    }

    #[test]
    fn offer_rules() {
        let rel = || parse_release(JSON);
        let bare = || Some(Release { setup: None, ..rel().unwrap() });
        assert_eq!(offer(rel(), "2.1.1", Some("2.2.0"), false, true), Offer::None, "skipped, automatic");
        assert_eq!(offer(rel(), "2.1.1", Some("2.2.0"), true, true), Offer::Install(rel().unwrap()), "skipped, manual");
        assert_eq!(offer(rel(), "2.1.1", None, false, false), Offer::Page(rel().unwrap()), "portable");
        assert_eq!(offer(bare(), "2.1.1", None, false, false), Offer::Page(bare().unwrap()), "portable needs no asset");
        assert_eq!(offer(bare(), "2.1.1", None, true, true), Offer::None, "installed, no setup asset");
        assert_eq!(offer(rel(), "2.2.0", None, true, true), Offer::None, "not newer");
        assert_eq!(offer(None, "2.1.1", None, true, true), Offer::None, "no release");
    }
}
