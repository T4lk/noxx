//! The Windows side of [`super`]: starting the browser in a job (so it never outlives noxx),
//! and the private pipe that reads the cookies.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, HWND, LPARAM, WAIT_OBJECT_0};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList, ResumeThread, UpdateProcThreadAttribute, WaitForSingleObject,
    CREATE_SUSPENDED, EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTUPINFOEXW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, ShowWindow,
    SW_RESTORE, WM_CLOSE,
};

use super::{after, describe, login_of, profiles_dir, After, AutoClose, Closed, Cookie, Step, PREFIX};
use crate::AppHandle;

const SIGN_IN_URL: &str = "https://soundcloud.com/signin";
/// Where SoundCloud keeps login cookies; only cookies sent to these are asked for.
const COOKIE_URLS: [&str; 4] =
    ["https://soundcloud.com/", "https://secure.soundcloud.com/oauth/token", "https://api-auth.soundcloud.com/", "https://api-v2.soundcloud.com/"];
/// Long enough to look up a password and a code from a phone.
const OPEN_FOR: Duration = Duration::from_secs(20 * 60);
/// A browser saves its cookies within 30 s; a process that stays without a window gets that.
const LINGER: Duration = Duration::from_secs(40);

/// Process id of the browser that shows the sign-in window (0 = none).
static OPEN: Mutex<u32> = Mutex::new(0);
/// "Finish" was pressed.
static FINISH: AtomicBool = AtomicBool::new(false);
/// Sign-in profiles that exist right now.
static PROFILES: AtomicUsize = AtomicUsize::new(0);

fn browser() -> Option<PathBuf> {
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    ["Google\\Chrome\\Application\\chrome.exe", "Microsoft\\Edge\\Application\\msedge.exe", "BraveSoftware\\Brave-Browser\\Application\\brave.exe"]
        .iter()
        .find_map(|exe| roots.iter().map(|r| r.join(exe)).find(|p| p.is_file()))
}

pub fn available() -> bool {
    // Asked while drawing.
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| browser().is_some())
}

pub fn to_front() -> bool {
    let pid = *OPEN.lock().unwrap();
    let Some(w) = (pid != 0).then(|| windows_of(pid).into_iter().next()).flatten() else { return pid != 0 };
    unsafe {
        if IsIconic(w as HWND) != 0 {
            ShowWindow(w as HWND, SW_RESTORE);
        }
        SetForegroundWindow(w as HWND);
    }
    true
}

pub fn finish() {
    FINISH.store(true, Ordering::SeqCst);
}

pub fn close() {
    if PROFILES.load(Ordering::SeqCst) == 0 {
        return;
    }
    // Ends the one going on; its thread closes the window and cleans up.
    crate::browser_login::begin();
    let end = Instant::now() + Duration::from_secs(3);
    while PROFILES.load(Ordering::SeqCst) > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Forgets the open window and deletes the profile, whatever happened.
struct Cleanup(PathBuf);

impl Cleanup {
    fn new(dir: PathBuf) -> Self {
        PROFILES.fetch_add(1, Ordering::SeqCst);
        Cleanup(dir)
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        *OPEN.lock().unwrap() = 0;
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                break;
            }
            // The browser's last processes let go of their files a moment later.
            std::thread::sleep(Duration::from_millis(150));
        }
        PROFILES.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn run(app: AppHandle) -> Result<String, String> {
    let exe = browser().ok_or("noxx needs Edge or Chrome for the sign-in window. Use your browser instead.")?;
    let log = |level: &str, text: &str| crate::logging::line(&app.data_dir, level, &format!("sign-in window: {text}"));
    let mine = crate::browser_login::begin();
    let cancelled = || !crate::browser_login::is_current(mine);
    let dir = profiles_dir(&app.paths).join(format!("{PREFIX}{}-{mine}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cleanup = Cleanup::new(dir.clone());
    new_profile(&dir).map_err(|e| format!("Couldn't prepare the sign-in window: {e}"))?;

    let step = |s: Step| app.events.emit(crate::CoreEvent::SignInWindow(s));
    let mut auto = Some(AutoClose::default());
    let mut again = false;
    let (token, refresh_token) = loop {
        let mut args = profile_args(&dir);
        args.extend(["--new-window".into(), "--window-size=1040,820".into(), SIGN_IN_URL.into()]);
        FINISH.store(false, Ordering::SeqCst);
        let b = Browser::start(&exe, &args, None).map_err(|e| format!("Couldn't open the sign-in window: {e}"))?;
        *OPEN.lock().unwrap() = b.pid;
        log("info", if again { "opened again" } else { "opened" });
        step(Step::Open { again });
        let Some(by) = wait_closed(&b, &cancelled, &mut auto, &|s| step(s)) else {
            return Err(if cancelled() { "Sign-in was started again.".into() } else { "The sign-in window was open for too long. Try again.".to_string() });
        };
        step(Step::Finishing);
        b.finish();
        *OPEN.lock().unwrap() = 0;

        let cookies = read_cookies(&exe, &dir, &COOKIE_URLS).map_err(|e| {
            log("warn", &format!("reading the login failed: {e}"));
            "noxx couldn't read the login from the sign-in window. Try again, or choose \u{201c}Use my browser\u{201d} to connect for a day.".to_string()
        })?;
        log("info", &format!("closed ({by:?}), found: {}", describe(&cookies)));
        if cancelled() {
            return Err("Sign-in was started again.".into());
        }
        match after(by, login_of(&cookies)) {
            After::TakeOver(token, refresh) => break (token, refresh),
            After::GiveUp => return Err("The window was closed before you were signed in to SoundCloud.".into()),
            After::Reopen => {
                // Once is enough: from here on the user says when.
                auto = None;
                again = true;
            }
        }
    };
    drop(cleanup);
    let ctx = crate::soundcloud::BrowserContext { refresh_token, ..Default::default() };
    let sc = app.sc.clone();
    app.rt.block_on(sc.login_with_browser_token(&token, ctx)).map(|s| s.username).map_err(|e| e.to_string())
}

/// An empty profile that never offers to keep the password.
fn new_profile(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("Default"))?;
    std::fs::write(dir.join("Default").join("Preferences"), br#"{"credentials_enable_service":false,"profile":{"password_manager_enabled":false}}"#)
}

fn profile_args(dir: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", dir.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        // Nothing of a Windows or browser account comes into this profile.
        "--disable-sync".into(),
        "--disable-features=msImplicitSignin".into(),
        "--disable-background-mode".into(),
        "--edge-skip-compat-layer-relaunch".into(),
    ]
}

/// Waits until the window is closed: by the user, or by noxx once `auto` or "Finish" says so.
/// None: cancelled or open for too long.
fn wait_closed(b: &Browser, cancelled: &dyn Fn() -> bool, auto: &mut Option<AutoClose>, step: &dyn Fn(Step)) -> Option<Closed> {
    let end = Instant::now() + OPEN_FOR;
    let mut seen = false;
    let mut gone: Option<Instant> = None;
    let mut asked: Option<(Closed, Instant)> = None;
    while Instant::now() < end && !cancelled() {
        let by = asked.map_or(Closed::User, |(by, _)| by);
        if b.wait(Duration::from_millis(250)) {
            return Some(by);
        }
        let windows = windows_of(b.pid);
        let shown = !windows.is_empty();
        seen |= shown;
        if shown || !seen {
            gone = None;
        } else if gone.get_or_insert_with(Instant::now).elapsed() > LINGER {
            return Some(by);
        }
        // Closed the way the user would: the browser saves its cookies on the way out.
        let ask = if FINISH.swap(false, Ordering::SeqCst) {
            Some(Closed::Finish)
        } else if asked.is_none() && auto.as_mut().is_some_and(|a| a.done(&windows.iter().map(|w| title_of(*w)).collect::<Vec<_>>(), Instant::now())) {
            Some(Closed::Auto)
        } else {
            None
        };
        if let Some(by) = ask.filter(|_| shown) {
            asked = Some((by, Instant::now()));
            step(Step::Finishing);
            for w in windows {
                unsafe { PostMessageW(w as HWND, WM_CLOSE, 0, 0) };
            }
        } else if shown && asked.is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(10)) {
            // It didn't want to close (a question in the page): the user decides.
            asked = None;
            *auto = None;
            step(Step::Open { again: false });
        }
    }
    None
}

fn title_of(w: isize) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(w as HWND, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The visible titled top-level windows of a process.
fn windows_of(pid: u32) -> Vec<isize> {
    struct Find(u32, Vec<isize>);
    unsafe extern "system" fn each(w: HWND, p: LPARAM) -> i32 {
        // SAFETY: `p` is the `Find` below, alive for the whole EnumWindows call.
        let f = unsafe { &mut *(p as *mut Find) };
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(w, &mut pid);
            if pid == f.0 && IsWindowVisible(w) != 0 && GetWindowTextLengthW(w) > 0 {
                f.1.push(w as isize);
            }
        }
        1
    }
    let mut f = Find(pid, Vec::new());
    unsafe { EnumWindows(Some(each), &mut f as *mut Find as LPARAM) };
    f.1
}

// ---------------------------------------------------------------- cookies

/// Reads the cookies `urls` would get from a closed profile. The browser runs without a
/// window, on an empty page.
fn read_cookies(exe: &Path, dir: &Path, urls: &[&str]) -> Result<Vec<Cookie>, String> {
    let e = |e: std::io::Error| e.to_string();
    let (their_in, our_out) = pipe().map_err(e)?;
    let (our_in, their_out) = pipe().map_err(e)?;
    for h in [&their_in, &their_out] {
        unsafe { SetHandleInformation(h.as_raw_handle() as HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    }
    let mut args = profile_args(dir);
    args.extend([
        "--headless=new".into(),
        "--remote-debugging-pipe".into(),
        format!("--remote-debugging-io-pipes={},{}", their_in.as_raw_handle() as usize, their_out.as_raw_handle() as usize),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-extensions".into(),
        "about:blank".into(),
    ]);
    let b = Browser::start(exe, &args, Some([&their_in, &their_out])).map_err(e)?;
    // Only the browser holds its ends now: when it exits, reading ends.
    drop((their_in, their_out));
    let mut c = Cdp::new(our_in.into(), our_out.into());
    let target = c.call("Target.createTarget", json!({ "url": "about:blank" }), None)?;
    let session = c.call("Target.attachToTarget", json!({ "targetId": target["targetId"], "flatten": true }), None)?;
    let session = session["sessionId"].as_str().ok_or("no session")?.to_string();
    let v = c.call("Network.getCookies", json!({ "urls": urls }), Some(&session))?;
    let _ = c.send("Browser.close", json!({}), None);
    b.wait(Duration::from_secs(5));
    b.finish();
    Ok(v["cookies"].as_array().into_iter().flatten().map(cookie_of).collect())
}

fn cookie_of(v: &Value) -> Cookie {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Cookie { name: s("name"), value: s("value"), http_only: v["httpOnly"].as_bool() == Some(true) }
}

/// DevTools messages over the pipe: JSON, each ended by a zero byte.
struct Cdp {
    out: std::fs::File,
    rx: std::sync::mpsc::Receiver<Value>,
    id: u64,
}

impl Cdp {
    fn new(mut input: std::fs::File, out: std::fs::File) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 16 * 1024]);
            while let Ok(n) = input.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                while let Some(end) = buf.iter().position(|b| *b == 0) {
                    let one: Vec<u8> = buf.drain(..=end).collect();
                    if serde_json::from_slice(&one[..end]).is_ok_and(|v: Value| tx.send(v).is_err()) {
                        return;
                    }
                }
            }
        });
        Self { out, rx, id: 0 }
    }

    fn send(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<u64, String> {
        self.id += 1;
        let mut m = json!({ "id": self.id, "method": method, "params": params });
        if let Some(s) = session {
            m["sessionId"] = s.into();
        }
        let mut bytes = m.to_string().into_bytes();
        bytes.push(0);
        self.out.write_all(&bytes).map_err(|e| format!("{method}: {}", e.kind()))?;
        Ok(self.id)
    }

    fn call(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<Value, String> {
        let id = self.send(method, params, session)?;
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let mut v = self.rx.recv_timeout(left).map_err(|_| format!("{method}: no answer"))?;
            if v["id"].as_u64() == Some(id) {
                return if v["error"].is_object() { Err(format!("{method}: refused")) } else { Ok(v["result"].take()) };
            }
        }
    }
}

// ---------------------------------------------------------------- processes

fn owned(h: HANDLE) -> OwnedHandle {
    // SAFETY: only called with handles this module just created.
    unsafe { OwnedHandle::from_raw_handle(h as _) }
}

/// An anonymous pipe: (read end, write end), not inherited by anyone.
fn pipe() -> std::io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut r, mut w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
    if unsafe { CreatePipe(&mut r, &mut w, std::ptr::null(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((owned(r), owned(w)))
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// `exe args…` as one command line. Arguments never hold quotes; one ending in a backslash
/// gets it doubled so it can't swallow the closing quote.
fn command_line(exe: &Path, args: &[String]) -> String {
    let mut line = format!("\"{}\"", exe.display());
    for a in args {
        let tail = if a.ends_with('\\') { "\\" } else { "" };
        line.push_str(&format!(" \"{a}{tail}\""));
    }
    line
}

/// A browser and everything it starts, in a job that ends with noxx.
struct Browser {
    pid: u32,
    process: OwnedHandle,
    job: OwnedHandle,
}

impl Browser {
    /// Only the handles in `pass` are inherited.
    fn start(exe: &Path, args: &[String], pass: Option<[&OwnedHandle; 2]>) -> std::io::Result<Browser> {
        let last = std::io::Error::last_os_error;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(last());
            }
            let job = owned(job);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.as_raw_handle() as HANDLE,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                size_of_val(&limits) as u32,
            );

            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            let handles: Vec<HANDLE> = pass.iter().flatten().map(|h| h.as_raw_handle() as HANDLE).collect();
            let mut list: Vec<usize> = Vec::new();
            if !handles.is_empty() {
                let mut size = 0usize;
                InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
                list = vec![0; size.div_ceil(size_of::<usize>())];
                si.lpAttributeList = list.as_mut_ptr() as _;
                if InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &mut size) == 0 {
                    return Err(last());
                }
                let ok = UpdateProcThreadAttribute(
                    si.lpAttributeList,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr() as *const _,
                    size_of_val(&handles[..]),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                if ok == 0 {
                    let e = last();
                    DeleteProcThreadAttributeList(si.lpAttributeList);
                    return Err(e);
                }
            }
            let mut line = wide(OsStr::new(&command_line(exe, args)));
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                wide(exe.as_os_str()).as_ptr(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                (!handles.is_empty()) as i32,
                CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
                std::ptr::null(),
                std::ptr::null(),
                &si.StartupInfo,
                &mut pi,
            );
            let e = last();
            if !list.is_empty() {
                DeleteProcThreadAttributeList(si.lpAttributeList);
            }
            if ok == 0 {
                return Err(e);
            }
            let (process, thread) = (owned(pi.hProcess), owned(pi.hThread));
            AssignProcessToJobObject(job.as_raw_handle() as HANDLE, pi.hProcess);
            ResumeThread(thread.as_raw_handle() as HANDLE);
            Ok(Browser { pid: pi.dwProcessId, process, job })
        }
    }

    /// True once the browser has exited.
    fn wait(&self, max: Duration) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle() as HANDLE, max.as_millis() as u32) == WAIT_OBJECT_0 }
    }

    /// Lets the helper processes exit too, then ends what is left (the profile must be free).
    fn finish(&self) {
        let job = self.job.as_raw_handle() as HANDLE;
        for _ in 0..30 {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
            let size = size_of_val(&info) as u32;
            let ok = unsafe { QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &mut info as *mut _ as *mut _, size, std::ptr::null_mut()) };
            if ok == 0 || info.ActiveProcesses == 0 {
                break;
            }
            // Only helpers are waited for; a browser that stays is ended below.
            if !self.wait(Duration::ZERO) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        unsafe { TerminateJobObject(job, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_are_quoted() {
        let l = command_line(Path::new(r"C:\Program Files\x\b.exe"), &["--user-data-dir=C:\\a b\\".into(), "about:blank".into()]);
        assert_eq!(l, r#""C:\Program Files\x\b.exe" "--user-data-dir=C:\a b\\" "about:blank""#);
    }

    /// The whole hand-over against a local page, with the installed browser and no window:
    /// a script-proof cookie set in one run is read back in the next, and cookies of other
    /// sites are not. cargo test -p noxx-core reads_cookies_of_a_closed -- --ignored
    #[test]
    #[ignore]
    fn reads_cookies_of_a_closed_profile() {
        let exe = browser().expect("Edge or Chrome");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = hits.clone();
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let Ok(mut s) = s else { break };
                let mut b = [0u8; 4096];
                let _ = s.read(&mut b);
                n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nSet-Cookie: oauth_refresh_token=Secret_1; Max-Age=9999; Path=/; HttpOnly\r\nSet-Cookie: oauth_token=2-1; Max-Age=9999; Path=/\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
        });
        let dir = std::env::temp_dir().join(format!("noxx signin test {}", std::process::id()));
        let _c = Cleanup::new(dir.clone());
        new_profile(&dir).unwrap();
        // The "user's" visit (no window either, as this is a test), closed after the page came.
        let mut args = profile_args(&dir);
        args.extend(["--headless=new".into(), "--dump-dom".into(), format!("http://127.0.0.1:{port}/")]);
        let b = Browser::start(&exe, &args, None).unwrap();
        assert!(b.wait(Duration::from_secs(30)), "the browser should exit by itself");
        b.finish();
        let before = hits.load(std::sync::atomic::Ordering::SeqCst);
        assert!(before > 0);
        let mine = read_cookies(&exe, &dir, &[&format!("http://127.0.0.1:{port}/")]).unwrap();
        assert_eq!(login_of(&mine), Some(("2-1".into(), "Secret_1".into())));
        assert_eq!(describe(&mine), "oauth_refresh_token (http only), oauth_token");
        assert_eq!(read_cookies(&exe, &dir, &COOKIE_URLS).unwrap(), []);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), before, "reading contacts no site");
    }
}
