//! Update check: reads the latest GitHub release, decides what to offer, and shows a native dialog.

use crate::settings;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::core::BOOL;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetSystemMetrics, HICON, ICON_SMALL, IDCANCEL, SM_CXICON, SM_CXSMICON, SW_SHOWNORMAL, SendMessageW, WM_SETICON,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, w};

const API: &str = "https://api.github.com/repos/Zureor/Duskshift/releases/latest";
const UNINSTALL_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{6C2B1E0A-5D7F-4E2B-9A61-3F0D8C4B7E15}_is1");
const MAIN: i32 = 100;
const LATER: i32 = 101;
const DONE: i32 = 103;

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release's web page.
    pub page: String,
    /// The setup file, if the release has one.
    pub setup: Option<Asset>,
    /// Release notes as plain text.
    pub notes: String,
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
    let notes = notes_text(v["body"].as_str().unwrap_or(""));
    Some(Release { version, page, setup, notes })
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
#[derive(Default)]
struct Ctx {
    page: String,
    /// Download size; 0 for dialogs without a progress bar.
    size: u64,
    got: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    /// Title-bar icon, set once the dialog exists.
    small_icon: HICON,
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM, data: isize) -> HRESULT {
    let ctx = unsafe { &*(data as *const Ctx) };
    match TASKDIALOG_NOTIFICATIONS(msg as i32) {
        TDN_HYPERLINK_CLICKED => open(&ctx.page),
        TDN_CREATED => unsafe {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(ctx.small_icon.0 as isize)));
            if ctx.size > 0 {
                SendMessageW(hwnd, TDM_SET_PROGRESS_BAR_RANGE.0 as u32, None, Some(LPARAM(1000 << 16)));
            }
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

/// What one dialog shows. Buttons are (id, label), the first is the default.
#[derive(Default)]
struct Dlg<'a> {
    main: &'a str,
    content: &'a str,
    buttons: &'a [(i32, &'a str)],
    /// Checkbox text, if the dialog has one.
    verify: Option<&'a str>,
    /// Release notes shown under a "What's new" expander, with a link to the full page.
    notes: &'a str,
    progress: bool,
}

/// The app's own icon (resource 1, embedded by build.rs) at a given size.
fn app_icon(size: i32) -> HICON {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        LoadIconWithScaleDown(Some(hinst.into()), PCWSTR(1 as _), size, size).unwrap_or_default()
    }
}

/// Shows a task dialog. Returns the id of the button pressed (IDCANCEL if closed) and whether
/// the checkbox was ticked.
fn dialog(d: Dlg, ctx: &mut Ctx) -> (i32, bool) {
    let text = |s: &str| HSTRING::from(s);
    let (main, content, verify) = (text(d.main), text(d.content), text(d.verify.unwrap_or("")));
    let notes = text(&if d.notes.is_empty() { String::new() } else { format!("{}\n\n<a href=\"x\">Full release notes</a>", d.notes) });
    let labels: Vec<HSTRING> = d.buttons.iter().map(|b| text(b.1)).collect();
    let btns: Vec<TASKDIALOG_BUTTON> = d
        .buttons
        .iter()
        .zip(&labels)
        .map(|(b, l)| TASKDIALOG_BUTTON { nButtonID: b.0, pszButtonText: PCWSTR(l.as_ptr()) })
        .collect();
    let opt = |h: &HSTRING| if h.is_empty() { PCWSTR::null() } else { PCWSTR(h.as_ptr()) };
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_ENABLE_HYPERLINKS | TDF_USE_HICON_MAIN;
    if d.progress {
        flags |= TDF_SHOW_PROGRESS_BAR | TDF_CALLBACK_TIMER;
    }
    let (big, small) = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON)) };
    let main_icon = app_icon(big);
    ctx.small_icon = app_icon(small);
    let cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: flags,
        dwCommonButtons: if d.progress { TDCBF_CANCEL_BUTTON } else { TASKDIALOG_COMMON_BUTTON_FLAGS(0) },
        pszWindowTitle: w!("DuskShift"),
        Anonymous1: TASKDIALOGCONFIG_0 { hMainIcon: main_icon },
        pszMainInstruction: PCWSTR(main.as_ptr()),
        pszContent: opt(&content),
        cButtons: btns.len() as u32,
        pButtons: btns.as_ptr(),
        nDefaultButton: d.buttons.first().map_or(0, |b| b.0),
        pszVerificationText: opt(&verify),
        pszExpandedInformation: opt(&notes),
        pszCollapsedControlText: w!("What's new"),
        pszExpandedControlText: w!("Hide what's new"),
        pfCallback: Some(callback),
        lpCallbackData: ctx as *const Ctx as isize,
        ..Default::default()
    };
    let (mut pressed, mut checked) = (IDCANCEL.0, BOOL(0));
    let _ = unsafe { TaskDialogIndirect(&cfg, Some(&mut pressed), None, Some(&mut checked)) };
    unsafe {
        let _ = DestroyIcon(main_icon);
        let _ = DestroyIcon(ctx.small_icon);
    }
    (pressed, checked.as_bool())
}

fn notice(main: &str, content: &str) {
    dialog(Dlg { main, content, buttons: &[(LATER, "OK")], ..Default::default() }, &mut Ctx::default());
}

/// Release notes as plain text: headings and bullets kept, markdown marks dropped, the
/// "Downloads" section and anything after it left out (the dialog's buttons cover that).
fn notes_text(body: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in body.lines().map(str::trim_end) {
        let l = line.replace("**", "").replace('`', "");
        if let Some(h) = l.strip_prefix("#").map(|h| h.trim_start_matches('#').trim()) {
            if h.eq_ignore_ascii_case("downloads") {
                break;
            }
            out.push(h.to_string());
        } else if let Some(b) = l.strip_prefix("- ").or(l.strip_prefix("* ")) {
            out.push(format!("\u{2022} {b}"));
        } else if !l.trim().is_empty() && !l.starts_with('>') {
            out.push(l);
        }
    }
    let text = out.join("\n");
    match text.char_indices().nth(1000) {
        Some((i, _)) => format!("{}\u{2026}", &text[..i]),
        None => text,
    }
}

/// Runs one check, blocking (call it on its own thread). `manual` comes from the tray menu: it
/// reports errors and "up to date", and still offers a skipped version.
pub fn check(manual: bool) {
    let path = settings::default_path();
    remove_old_setups(&std::env::temp_dir());
    // Read without settings::load: that renames a broken file, and the tray wouldn't know.
    let updates = read_updates(&path);
    if !manual && !updates.as_ref().is_some_and(|u| u.auto_check) {
        return; // turned off since the tray started, or the file can't be read right now
    }
    let skipped = updates.as_ref().and_then(|u| u.skipped.clone());
    let local = env!("CARGO_PKG_VERSION");
    let fetched = get(API).and_then(|b| parse_release(&String::from_utf8_lossy(&b)));
    let failed = fetched.is_none();
    let rel = match offer(fetched, local, skipped.as_deref(), manual, installed()) {
        Offer::None if manual && failed => {
            return notice("Couldn't check for updates", "Check your internet connection and try again.");
        }
        Offer::None if manual => return notice("DuskShift is up to date", &format!("You have the latest version, {local}.")),
        Offer::None => return,
        o => o,
    };
    let (Offer::Install(r) | Offer::Page(r)) = &rel else { return };
    let install_now = matches!(rel, Offer::Install(_));
    let (main, content) = if install_now {
        (format!("DuskShift {} is ready", r.version), format!("You have {local}. Updating takes a few seconds and keeps your settings."))
    } else {
        (
            format!("DuskShift {} is available", r.version),
            format!("You have {local}. Download the new duskshift.exe and use it in place of this one. Your settings stay as they are."),
        )
    };
    let mut ctx = Ctx { page: r.page.clone(), ..Default::default() };
    let (pressed, skip) = dialog(
        Dlg {
            main: &main,
            content: &content,
            buttons: &[(MAIN, if install_now { "Update now" } else { "Open download page" }), (LATER, "Later")],
            verify: Some("Don't remind me about this version"),
            notes: &r.notes,
            progress: false,
        },
        &mut ctx,
    );
    if skip_wanted(pressed, skip, install_now) && updates.is_some() {
        let v = r.version.clone();
        let _ = settings::edit(&path, &settings::Settings::default(), |s| s.updates.skipped = Some(v));
    }
    match (pressed, &rel) {
        (MAIN, Offer::Page(r)) => open(&r.page),
        (MAIN, Offer::Install(r)) => install(r),
        _ => {}
    }
}

/// The `[updates]` part of the settings file, read without side effects. A missing file gives
/// the defaults; a file that doesn't parse gives `None`.
fn read_updates(path: &std::path::Path) -> Option<settings::Updates> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str::<settings::Settings>(&text).ok().map(|s| s.updates),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(settings::Updates::default()),
        Err(_) => None,
    }
}

/// "Don't remind me" counts however the dialog closed, except when the user chose to install
/// that very version.
fn skip_wanted(pressed: i32, checked: bool, install_now: bool) -> bool {
    checked && !(pressed == MAIN && install_now)
}

/// Deletes setups an earlier update downloaded (they can't delete themselves while running).
fn remove_old_setups(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("DuskShift-Setup-") && name.ends_with(".exe") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Downloads the setup with a progress dialog, then runs it silently. The installer stops this
/// app, replaces the exe and starts the new one; settings in %APPDATA% are not touched.
fn install(r: &Release) {
    let Some(setup) = &r.setup else { return };
    let dest = std::env::temp_dir().join(format!("DuskShift-Setup-{}.exe", r.version));
    let mut ctx = Ctx { page: r.page.clone(), size: setup.size, ..Default::default() };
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
    let main = format!("Downloading DuskShift {}", r.version);
    let (pressed, _) = dialog(Dlg { main: &main, progress: true, ..Default::default() }, &mut ctx);
    if pressed != DONE {
        cancel.store(true, Ordering::Relaxed);
    }
    let ok = worker.join().unwrap_or(false);
    if pressed != DONE {
        let _ = std::fs::remove_file(&dest);
        return;
    }
    if !ok {
        let mut ctx = Ctx { page: r.page.clone(), ..Default::default() };
        let content = "Try again later, or get the setup from the <a href=\"x\">release page</a>.";
        dialog(Dlg { main: "Download failed", content, buttons: &[(LATER, "OK")], ..Default::default() }, &mut ctx);
        return;
    }
    let started = unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(dest.as_os_str()), w!("/SILENT /SUPPRESSMSGBOXES /NORESTART"), PCWSTR::null(), SW_SHOWNORMAL)
    };
    if started.0 as isize <= 32 {
        // Blocked (antivirus, policy) or cancelled at a prompt: say so instead of doing nothing.
        let mut ctx = Ctx { page: r.page.clone(), ..Default::default() };
        let content = "Windows didn't start the installer. Get the setup from the <a href=\"x\">release page</a> instead.";
        dialog(Dlg { main: "Couldn't start the update", content, buttons: &[(LATER, "OK")], ..Default::default() }, &mut ctx);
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

    const JSON: &str = r#"{"tag_name":"v2.2.0","html_url":"https://github.com/Zureor/Duskshift/releases/tag/v2.2.0","body":"- Faster.",
        "assets":[{"name":"duskshift.exe","browser_download_url":"https://x/duskshift.exe","size":9},
                  {"name":"DuskShift-Setup-2.2.0.exe","browser_download_url":"https://x/setup.exe","size":1234}]}"#;

    #[test]
    fn parse_release_picks_the_setup_asset() {
        let r = parse_release(JSON).unwrap();
        assert_eq!(r.version, "2.2.0");
        assert_eq!(r.page, "https://github.com/Zureor/Duskshift/releases/tag/v2.2.0");
        assert_eq!(r.setup, Some(Asset { url: "https://x/setup.exe".into(), size: 1234 }));
        assert_eq!(r.notes, "\u{2022} Faster.");
        let bare = parse_release(r#"{"tag_name":"v2.2.0","html_url":"p","assets":[]}"#).unwrap();
        assert_eq!(bare.setup, None);
        assert_eq!(parse_release("not json"), None);
    }

    #[test]
    fn notes_are_plain_text_without_the_downloads_section() {
        let body = "## Fixed\r\n- **Settings could be lost.** Now fixed.\r\n\r\n## Downloads\r\n- **x.exe**: setup\r\n\r\n> not signed";
        assert_eq!(notes_text(body), "Fixed\n\u{2022} Settings could be lost. Now fixed.");
        assert_eq!(notes_text(""), "");
        let long = "- a\n".repeat(1000);
        assert!(notes_text(&long).chars().count() <= 1001, "capped, with an ellipsis");
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("duskshift-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reading_update_settings_never_moves_a_broken_file() {
        let dir = tmp("read");
        let p = dir.join("settings.toml");
        std::fs::write(&p, "mode = \"manual\n[updates]\nauto_check = false\n").unwrap(); // typo: unclosed quote
        assert_eq!(read_updates(&p), None);
        assert!(p.exists() && !p.with_extension("toml.bak").exists(), "the user's file stays where it is");
        std::fs::write(&p, "[updates]\nauto_check = false\nskipped = \"2.2.0\"\n").unwrap();
        let u = read_updates(&p).unwrap();
        assert!(!u.auto_check);
        assert_eq!(u.skipped.as_deref(), Some("2.2.0"));
        assert_eq!(read_updates(&dir.join("missing.toml")), Some(settings::Updates::default()));
    }

    #[test]
    fn skip_is_saved_unless_updating_now() {
        assert!(skip_wanted(LATER, true, true));
        assert!(skip_wanted(IDCANCEL.0, true, true), "closed with the box ticked");
        assert!(skip_wanted(MAIN, true, false), "portable: opened the page, still asked not to be reminded");
        assert!(!skip_wanted(MAIN, true, true), "installing it: nothing to skip");
        assert!(!skip_wanted(LATER, false, true));
    }

    #[test]
    fn old_setups_are_removed() {
        let dir = tmp("setups");
        for f in ["DuskShift-Setup-2.1.1.exe", "DuskShift-Setup-2.2.0.exe", "other.exe"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        remove_old_setups(&dir);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["other.exe"]);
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
