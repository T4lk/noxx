//! Tray icon with the menu Show/Hide noxx, Play/Pause, Next, Previous, Quit. A left click
//! shows the window (system.rs `build_tray`; the Tauri menu only had Show and Quit). On
//! Windows a right click opens noxx's own menu (`ui::tray_popup`) instead.
//!
//! - Windows: `Shell_NotifyIconW` on its own message thread (noxx-switcher app-shell
//!   `win/tray.rs`), icon = resource 1 embedded by build.rs.
//! - Linux: StatusNotifierItem over D-Bus via `ksni` (pure Rust, no gtk). Needs a tray host
//!   (KDE, waybar, GNOME with the AppIndicator extension...); without one the icon simply
//!   doesn't appear.
//! - Other platforms: no tray (`spawn` fails).

use std::sync::{Arc, Mutex};

use super::SystemEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Left click on the icon: bring the window back.
    Show,
    /// Menu "Show noxx" / "Hide noxx".
    ToggleWindow,
    PlayPause,
    Next,
    Previous,
    /// Open or close the mini player (the tray popup).
    MiniPlayer,
    /// Show the window on Settings (the tray popup).
    Settings,
    /// Right-click on Windows: the app draws its own menu at the cursor. Physical pixels:
    /// the cursor, and the work area (left, top, right, bottom) of the monitor it is on.
    Popup { x: i32, y: i32, work: [i32; 4] },
    Quit,
}

/// What the menu shows; shared with the platform thread.
#[derive(Debug, Clone)]
pub(crate) struct TrayState {
    pub playing: bool,
    pub window_visible: bool,
    pub tooltip: String,
    /// The main window (Windows): the menu reads its real state when it opens, so a
    /// minimized window offers "Show noxx".
    pub main_hwnd: Option<isize>,
}

impl Default for TrayState {
    fn default() -> Self {
        Self { playing: false, window_visible: true, tooltip: super::APP_NAME.into(), main_hwnd: None }
    }
}

/// Menu entries in order; `None` is a separator (the Linux menu; Windows draws its own).
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn menu_items(s: &TrayState) -> Vec<Option<(&'static str, TrayAction)>> {
    vec![
        Some((if s.window_visible { "Hide noxx" } else { "Show noxx" }, TrayAction::ToggleWindow)),
        None,
        Some((if s.playing { "Pause" } else { "Play" }, TrayAction::PlayPause)),
        Some(("Next", TrayAction::Next)),
        Some(("Previous", TrayAction::Previous)),
        None,
        Some(("Quit", TrayAction::Quit)),
    ]
}

/// The icon isn't up yet: at sign-in noxx can start before the taskbar does. It is tried
/// again until it is; a window that waits hidden for it comes up after a minute, or there
/// would be no way to it.
#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Waiting {
    tries: u32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Waiting {
    const EVERY_MS: u32 = 2000;
    const SHOW_AFTER: u32 = 30;

    /// One more try failed. True when the hidden window should be shown now.
    fn failed(&mut self, window_visible: bool) -> bool {
        self.tries = self.tries.saturating_add(1);
        self.tries == Self::SHOW_AFTER && !window_visible
    }
}

/// A live tray icon; removed on drop.
pub struct Tray {
    state: Arc<Mutex<TrayState>>,
    imp: platform::Imp,
}

impl Tray {
    pub(crate) fn spawn(tx: flume::Sender<SystemEvent>) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(TrayState::default()));
        let on_action: Arc<dyn Fn(TrayAction) + Send + Sync> = Arc::new(move |a| {
            let _ = tx.send(SystemEvent::Tray(a));
        });
        let imp = platform::Imp::spawn(state.clone(), on_action)?;
        Ok(Self { state, imp })
    }

    /// The icon is in the tray (at sign-in the taskbar may come up after noxx).
    pub fn is_up(&self) -> bool {
        self.imp.is_up()
    }

    /// Applies `f` and refreshes the icon when something changed (playback state is pushed
    /// every few seconds while playing).
    fn update(&self, f: impl FnOnce(&mut TrayState)) {
        let changed = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let before = (s.playing, s.window_visible, s.tooltip.clone(), s.main_hwnd);
            f(&mut s);
            before != (s.playing, s.window_visible, s.tooltip.clone(), s.main_hwnd)
        };
        if changed {
            self.imp.refresh();
        }
    }

    pub fn set_playing(&self, playing: bool) {
        self.update(|s| s.playing = playing);
    }

    pub fn set_window_visible(&self, visible: bool) {
        self.update(|s| s.window_visible = visible);
    }

    pub fn set_tooltip(&self, tip: &str) {
        self.update(|s| s.tooltip = tip.to_string());
    }

    pub fn set_main_window(&self, hwnd: Option<isize>) {
        self.update(|s| s.main_hwnd = hwnd);
    }
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::io;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, HICON, IDI_APPLICATION, KillTimer, LoadIconW,
        MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
        SetForegroundWindow, SetTimer, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER,
        WNDCLASSEXW,
    };

    use super::super::win::{app_icon, last_error, wide};
    use super::{TrayAction, TrayState, Waiting};

    const WM_TRAY: u32 = WM_APP + 1;
    const WM_REFRESH: u32 = WM_APP + 2;
    const ADD_TIMER: usize = 1;
    const CLASS_NAME: &str = "noxx-tray";

    struct Ctx {
        state: Arc<Mutex<TrayState>>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
        icon: HICON,
        taskbar_created: u32,
        up: Arc<AtomicBool>,
        waiting: Waiting,
    }

    thread_local! {
        static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    }

    fn notify_data(hwnd: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        for (i, u) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() {
            nid.szTip[i] = u;
        }
        nid
    }

    fn with_ctx<R>(f: impl FnOnce(&Ctx) -> R) -> Option<R> {
        CTX.with(|c| c.borrow().as_ref().map(f))
    }

    fn tip(c: &Ctx) -> String {
        c.state.lock().unwrap_or_else(|e| e.into_inner()).tooltip.clone()
    }

    /// Puts the icon in the tray, or tries again soon while there is no taskbar to put it in.
    fn add_icon(hwnd: HWND) {
        let Some(nid) = with_ctx(|c| notify_data(hwnd, c.icon, &tip(c))) else { return };
        // A slow taskbar can report a failure for an icon it did add: then it can be changed.
        // The context isn't borrowed here: messages to this window can come in meanwhile.
        let up = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 || Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 };
        let show = CTX.with(|c| {
            let mut c = c.borrow_mut();
            let c = c.as_mut()?;
            c.up.store(up, Ordering::SeqCst);
            if up {
                c.waiting = Waiting::default();
                unsafe { KillTimer(hwnd, ADD_TIMER) };
                return None;
            }
            if c.waiting.tries == 0 {
                log::info!("[system] tray: no taskbar yet ({}), trying again", last_error());
                unsafe { SetTimer(hwnd, ADD_TIMER, Waiting::EVERY_MS, None) };
            }
            let visible = c.state.lock().unwrap_or_else(|e| e.into_inner()).window_visible;
            c.waiting.failed(visible).then(|| c.on_action.clone())
        });
        if let Some(cb) = show {
            cb(TrayAction::Show);
        }
    }

    /// Asks the app for its own menu (`ui::tray_popup`) at the cursor.
    fn ask_popup(hwnd: HWND) {
        let Some(on_action) = with_ctx(|c| c.on_action.clone()) else {
            return;
        };
        let mut pt = POINT { x: 0, y: 0 };
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let work = unsafe {
            GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                let r = mi.rcWork;
                [r.left, r.top, r.right, r.bottom]
            } else {
                [pt.x - 400, pt.y - 600, pt.x + 400, pt.y]
            }
        };
        // The click gave this process the right to take the foreground; using it here lets
        // the popup come up focused (and close when it is clicked away from).
        unsafe { SetForegroundWindow(hwnd) };
        on_action(TrayAction::Popup { x: pt.x, y: pt.y, work });
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let taskbar_created = with_ctx(|c| c.taskbar_created);
        match msg {
            WM_TRAY => {
                match lp as u32 {
                    WM_RBUTTONUP => ask_popup(hwnd),
                    WM_LBUTTONUP => {
                        if let Some(cb) = with_ctx(|c| c.on_action.clone()) {
                            cb(TrayAction::Show);
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_REFRESH => {
                // Built first: `add_icon` may run while the shell call waits.
                if let Some(nid) = with_ctx(|c| notify_data(hwnd, c.icon, &tip(c))) {
                    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
                }
                0
            }
            WM_CLOSE => {
                if let Some(nid) = with_ctx(|c| notify_data(hwnd, c.icon, "")) {
                    unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
                }
                unsafe { DestroyWindow(hwnd) };
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            m if Some(m) == taskbar_created => {
                // Explorer (re)started: the icon is gone and must be added again.
                add_icon(hwnd);
                0
            }
            WM_TIMER if wp == ADD_TIMER => {
                add_icon(hwnd);
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    pub struct Imp {
        hwnd: usize,
        up: Arc<AtomicBool>,
    }

    impl Imp {
        pub fn spawn(state: Arc<Mutex<TrayState>>, on_action: Arc<dyn Fn(TrayAction) + Send + Sync>) -> io::Result<Self> {
            let (tx, rx) = std::sync::mpsc::channel::<io::Result<usize>>();
            let up = Arc::new(AtomicBool::new(false));
            let up_there = up.clone();
            std::thread::Builder::new().name("noxx-tray".into()).spawn(move || {
                let hinst = unsafe { GetModuleHandleW(null()) };
                let class = wide(CLASS_NAME);
                let mut wc: WNDCLASSEXW = unsafe { std::mem::zeroed() };
                wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
                wc.lpfnWndProc = Some(wndproc);
                wc.hInstance = hinst;
                wc.lpszClassName = class.as_ptr();
                // Registering an existing class again fails harmlessly.
                unsafe { RegisterClassExW(&wc) };
                let title = wide(super::super::APP_NAME);
                let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), hinst, null()) };
                if hwnd.is_null() {
                    let _ = tx.send(Err(last_error()));
                    return;
                }
                let icon: HICON = match app_icon(None) {
                    Some(h) => h as HICON,
                    None => unsafe { LoadIconW(null_mut(), IDI_APPLICATION) },
                };
                let tc = wide("TaskbarCreated");
                let taskbar_created = unsafe { RegisterWindowMessageW(tc.as_ptr()) };
                let ctx = Ctx { state, on_action, icon, taskbar_created, up: up_there, waiting: Waiting::default() };
                CTX.with(|c| *c.borrow_mut() = Some(ctx));
                add_icon(hwnd);
                let _ = tx.send(Ok(hwnd as usize));
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                CTX.with(|c| *c.borrow_mut() = None);
            })?;
            let hwnd = rx.recv().map_err(|_| io::Error::other("tray thread died"))??;
            Ok(Self { hwnd, up })
        }

        pub fn is_up(&self) -> bool {
            self.up.load(Ordering::SeqCst)
        }

        /// Tooltip changed; the popup reads the app's state when it opens.
        pub fn refresh(&self) {
            unsafe { PostMessageW(self.hwnd as HWND, WM_REFRESH, 0, 0) };
        }
    }

    impl Drop for Imp {
        fn drop(&mut self) {
            // Synchronous: on quit the process ends right after, and an icon whose
            // NIM_DELETE never ran stays in the tray until the mouse passes over it.
            let mut res = 0usize;
            let sent = unsafe { SendMessageTimeoutW(self.hwnd as HWND, WM_CLOSE, 0, 0, SMTO_ABORTIFHUNG, 1000, &mut res) };
            if sent == 0 {
                unsafe { PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0) };
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::io;
    use std::sync::{Arc, Mutex};

    use ksni::blocking::TrayMethods;

    use super::{TrayAction, TrayState, menu_items};

    struct Sni {
        state: Arc<Mutex<TrayState>>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
        icon: Vec<ksni::Icon>,
    }

    impl ksni::Tray for Sni {
        fn id(&self) -> String {
            super::super::APP_NAME.into()
        }
        fn title(&self) -> String {
            super::super::APP_NAME.into()
        }
        fn icon_name(&self) -> String {
            // Used when the host prefers themed icons and one is installed.
            if self.icon.is_empty() { "audio-x-generic".into() } else { String::new() }
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            let tip = self.state.lock().unwrap_or_else(|e| e.into_inner()).tooltip.clone();
            ksni::ToolTip { title: tip, ..Default::default() }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            (self.on_action)(TrayAction::Show);
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
            menu_items(&state)
                .into_iter()
                .map(|item| match item {
                    None => ksni::MenuItem::Separator,
                    Some((label, action)) => ksni::menu::StandardItem {
                        label: label.into(),
                        activate: Box::new(move |t: &mut Self| (t.on_action)(action)),
                        ..Default::default()
                    }
                    .into(),
                })
                .collect()
        }
    }

    pub struct Imp {
        handle: ksni::blocking::Handle<Sni>,
    }

    impl Imp {
        pub fn spawn(state: Arc<Mutex<TrayState>>, on_action: Arc<dyn Fn(TrayAction) + Send + Sync>) -> io::Result<Self> {
            let icon = icon_pixmaps();
            let tray = Sni { state, on_action, icon };
            // Without the D-Bus well-known name: several copies (multiInstance) can coexist.
            let handle = tray.disable_dbus_name(true).spawn().map_err(|e| io::Error::other(e.to_string()))?;
            Ok(Self { handle })
        }

        pub fn refresh(&self) {
            // `update` re-reads the menu, title and tooltip.
            self.handle.update(|_| {});
        }

        pub fn is_up(&self) -> bool {
            true
        }
    }

    impl Drop for Imp {
        fn drop(&mut self) {
            let _ = self.handle.shutdown();
        }
    }

    /// The PNG entries of assets/brand/noxx.ico (sizes 16..64) as ARGB32 for the SNI host.
    fn icon_pixmaps() -> Vec<ksni::Icon> {
        const ICO: &[u8] = include_bytes!("../../assets/brand/noxx.ico");
        super::ico_png_entries(ICO)
            .into_iter()
            .filter(|(w, _)| (16..=64).contains(w))
            .filter_map(|(_, png)| decode_argb(png))
            .collect()
    }

    fn decode_argb(png_bytes: &[u8]) -> Option<ksni::Icon> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        let px = &buf[..info.buffer_size()];
        let rgba: Vec<[u8; 4]> = match info.color_type {
            png::ColorType::Rgba => px.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect(),
            png::ColorType::Rgb => px.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => px.chunks_exact(2).map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            png::ColorType::Grayscale => px.iter().map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return None,
        };
        let data = rgba.into_iter().flat_map(|[r, g, b, a]| [a, r, g, b]).collect();
        Some(ksni::Icon { width: info.width as i32, height: info.height as i32, data })
    }

    #[cfg(test)]
    #[test]
    fn icon_decodes_to_argb() {
        let icons = icon_pixmaps();
        assert!(icons.len() >= 3, "{}", icons.len());
        for i in &icons {
            assert_eq!(i.data.len(), (i.width * i.height * 4) as usize);
            assert!(i.data.chunks(4).any(|p| p[0] > 0), "has opaque pixels");
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use std::io;
    use std::sync::{Arc, Mutex};

    use super::{TrayAction, TrayState};

    pub struct Imp;

    impl Imp {
        pub fn spawn(_: Arc<Mutex<TrayState>>, _: Arc<dyn Fn(TrayAction) + Send + Sync>) -> io::Result<Self> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "no tray on this platform yet"))
        }
        pub fn refresh(&self) {}
        pub fn is_up(&self) -> bool {
            false
        }
    }
}

/// `(width, png bytes)` of each PNG-compressed image in an .ico file.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn ico_png_entries(ico: &[u8]) -> Vec<(u32, &[u8])> {
    let u16_at = |o: usize| ico.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |o: usize| ico.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let Some(n) = u16_at(4) else { return vec![] };
    (0..n as usize)
        .filter_map(|i| {
            let e = 6 + 16 * i;
            let w = match *ico.get(e)? {
                0 => 256,
                w => w as u32,
            };
            let (size, off) = (u32_at(e + 8)? as usize, u32_at(e + 12)? as usize);
            let data = ico.get(off..off.checked_add(size)?)?;
            data.starts_with(b"\x89PNG").then_some((w, data))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_follows_state() {
        let mut s = TrayState::default();
        let labels = |s: &TrayState| menu_items(s).into_iter().flatten().map(|(l, _)| l).collect::<Vec<_>>();
        assert_eq!(labels(&s), ["Hide noxx", "Play", "Next", "Previous", "Quit"]);
        s.playing = true;
        s.window_visible = false;
        assert_eq!(labels(&s)[..2], ["Show noxx", "Pause"]);
        assert_eq!(menu_items(&s).last().unwrap().unwrap().1, TrayAction::Quit);
    }

    #[test]
    fn a_window_waiting_for_the_tray_comes_up_once() {
        let shown = |visible: bool| {
            let mut w = Waiting::default();
            (0..200).filter(|_| w.failed(visible)).count()
        };
        assert_eq!(shown(false), 1, "hidden with no icon to open it");
        assert_eq!(shown(true), 0, "it is on screen already");
        let mut w = Waiting::default();
        assert!(!w.failed(false), "the taskbar gets time to start");
    }

    #[test]
    fn app_icon_has_png_sizes() {
        let ico = include_bytes!("../../assets/brand/noxx.ico");
        let sizes: Vec<u32> = ico_png_entries(ico).iter().map(|(w, _)| *w).collect();
        assert!(sizes.contains(&32) && sizes.contains(&64), "{sizes:?}");
    }
}
