//! Windows taskbar thumbnail toolbar: previous / play-pause / next under the taskbar preview
//! of the main window (port of src-tauri/src/features/thumbbar.rs to windows-sys; the
//! ITaskbarList3 vtable is declared by hand since windows-sys has no COM wrappers).
//!
//! Clicks arrive as WM_COMMAND (THBN_CLICKED) on the window, so the window is subclassed;
//! they become [`SystemEvent::Thumb`]. Everything that touches the taskbar runs inside the
//! subclass procedure, i.e. on the UI thread: `set_playing` only posts a message there.
//! No-op on other platforms.

#[cfg(not(windows))]
use super::SystemEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbAction {
    Previous,
    PlayPause,
    Next,
}

const SIZE: i32 = 20;

#[derive(Clone, Copy)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
enum Glyph {
    Prev,
    Play,
    Pause,
    Next,
}

/// Is (x, y) inside the triangle a, b, c?
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn in_tri(x: f32, y: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let s = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| (p.0 - r.0) * (q.1 - r.1) - (q.0 - r.0) * (p.1 - r.1);
    let (d1, d2, d3) = (s((x, y), a, b), s((x, y), b, c), s((x, y), c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// White glyph on transparent, 4x supersampled for smooth edges. Premultiplied BGRA, top row first.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn glyph_pixels(g: Glyph) -> Vec<u8> {
    let inside = |x: f32, y: f32| -> bool {
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| x >= x0 && x <= x1 && y >= y0 && y <= y1;
        match g {
            Glyph::Play => in_tri(x, y, (6.0, 4.0), (6.0, 16.0), (16.0, 10.0)),
            Glyph::Pause => rect(5.0, 4.0, 8.5, 16.0) || rect(11.5, 4.0, 15.0, 16.0),
            Glyph::Next => in_tri(x, y, (4.0, 4.0), (4.0, 16.0), (13.0, 10.0)) || rect(13.5, 4.0, 16.0, 16.0),
            Glyph::Prev => in_tri(x, y, (16.0, 4.0), (16.0, 16.0), (7.0, 10.0)) || rect(4.0, 4.0, 6.5, 16.0),
        }
    };
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut hits = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    if inside(px as f32 + (sx as f32 + 0.5) / 4.0, py as f32 + (sy as f32 + 0.5) / 4.0) {
                        hits += 1;
                    }
                }
            }
            let a = (hits * 255 / 16) as u8;
            out.extend_from_slice(&[a, a, a, a]);
        }
    }
    out
}

#[cfg(windows)]
pub use imp::{install, set_playing};

/// Subclasses the main window and adds the buttons. **UI thread only** (the thread that
/// created the window). No-op off Windows.
#[cfg(not(windows))]
pub fn install(_hwnd: isize, _events: flume::Sender<SystemEvent>) {}

/// Play or pause icon on the middle button. Any thread. No-op off Windows.
#[cfg(not(windows))]
pub fn set_playing(_hwnd: isize, _playing: bool) {}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows_sys::Win32::UI::Shell::{
        DefSubclassProc, SetWindowSubclass, TaskbarList, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIcon, HICON, KillTimer, PostMessageW, RegisterWindowMessageW, SetTimer, WM_COMMAND, WM_TIMER,
    };
    use windows_sys::core::{GUID, HRESULT};

    use super::super::SystemEvent;
    use super::super::win::{hwnd, wide};
    use super::{Glyph, SIZE, ThumbAction, glyph_pixels};

    const ID_PREV: u32 = 1;
    const ID_PLAY: u32 = 2;
    const ID_NEXT: u32 = 3;
    const SUBCLASS_ID: usize = 0x6e6f7878; // "noxx"
    const RETRY_TIMER: usize = 0x6e6f7879;

    static EVENTS: Mutex<Option<flume::Sender<SystemEvent>>> = Mutex::new(None);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static SET_PLAYING_MSG: AtomicU32 = AtomicU32::new(0);
    static ADDED: AtomicBool = AtomicBool::new(false);
    static PLAYING: AtomicBool = AtomicBool::new(false);

    const IID_ITASKBARLIST3: GUID = GUID::from_u128(0xea1afb91_9e28_4b86_90e9_9e9f8a5eefaf);

    /// ITaskbarList3's vtable up to the thumb bar methods (IUnknown, ITaskbarList,
    /// ITaskbarList2, ITaskbarList3 in declaration order).
    #[repr(C)]
    struct TaskbarListVtbl {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        hr_init: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        add_tab: usize,
        delete_tab: usize,
        activate_tab: usize,
        set_active_alt: usize,
        mark_fullscreen_window: usize,
        set_progress_value: usize,
        set_progress_state: usize,
        register_tab: usize,
        unregister_tab: usize,
        set_tab_order: usize,
        set_tab_active: usize,
        thumb_bar_add_buttons: unsafe extern "system" fn(*mut c_void, HWND, u32, *const THUMBBUTTON) -> HRESULT,
        thumb_bar_update_buttons: unsafe extern "system" fn(*mut c_void, HWND, u32, *const THUMBBUTTON) -> HRESULT,
    }

    /// An ITaskbarList3 pointer, released on drop.
    struct Taskbar(*mut c_void);

    impl Taskbar {
        fn new() -> Option<Self> {
            let mut p: *mut c_void = std::ptr::null_mut();
            let hr = unsafe { CoCreateInstance(&TaskbarList, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ITASKBARLIST3, &mut p) };
            if hr < 0 || p.is_null() {
                return None;
            }
            let tb = Self(p);
            (unsafe { (tb.vtbl().hr_init)(tb.0) } >= 0).then_some(tb)
        }
        fn vtbl(&self) -> &TaskbarListVtbl {
            unsafe { &**(self.0 as *mut *const TaskbarListVtbl) }
        }
        fn add(&self, h: HWND, b: &[THUMBBUTTON]) -> HRESULT {
            unsafe { (self.vtbl().thumb_bar_add_buttons)(self.0, h, b.len() as u32, b.as_ptr()) }
        }
        fn update(&self, h: HWND, b: &[THUMBBUTTON]) -> HRESULT {
            unsafe { (self.vtbl().thumb_bar_update_buttons)(self.0, h, b.len() as u32, b.as_ptr()) }
        }
    }

    impl Drop for Taskbar {
        fn drop(&mut self) {
            unsafe { (self.vtbl().release)(self.0) };
        }
    }

    fn icon(g: Glyph) -> HICON {
        static ICONS: OnceLock<[isize; 4]> = OnceLock::new();
        let icons = ICONS.get_or_init(|| {
            let make = |g: Glyph| unsafe {
                let and_mask = vec![0u8; (SIZE * SIZE / 8) as usize];
                CreateIcon(std::ptr::null_mut(), SIZE, SIZE, 1, 32, and_mask.as_ptr(), glyph_pixels(g).as_ptr()) as isize
            };
            [make(Glyph::Prev), make(Glyph::Play), make(Glyph::Pause), make(Glyph::Next)]
        });
        icons[g as usize] as HICON
    }

    fn button(id: u32, g: Glyph, text: &str) -> THUMBBUTTON {
        let mut tip = [0u16; 260];
        for (i, c) in text.encode_utf16().take(259).enumerate() {
            tip[i] = c;
        }
        THUMBBUTTON { dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS, iId: id, iBitmap: 0, hIcon: icon(g), szTip: tip, dwFlags: THBF_ENABLED }
    }

    fn play_button() -> THUMBBUTTON {
        if PLAYING.load(Ordering::SeqCst) { button(ID_PLAY, Glyph::Pause, "Pause") } else { button(ID_PLAY, Glyph::Play, "Play") }
    }

    /// ThumbBarAddButtons works once per taskbar button; after that, update.
    fn add_buttons(h: HWND) {
        let Some(tb) = Taskbar::new() else { return };
        let buttons = [button(ID_PREV, Glyph::Prev, "Previous"), play_button(), button(ID_NEXT, Glyph::Next, "Next")];
        let hr = tb.add(h, &buttons);
        if hr >= 0 {
            ADDED.store(true, Ordering::SeqCst);
        } else {
            log::warn!("[thumbbar] add: 0x{hr:08x}");
        }
    }

    fn update_play(h: HWND) {
        if !ADDED.load(Ordering::SeqCst) {
            return add_buttons(h);
        }
        if let Some(tb) = Taskbar::new() {
            let _ = tb.update(h, &[play_button()]);
        }
    }

    unsafe extern "system" fn subclass(h: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
        let created = TASKBAR_CREATED.load(Ordering::SeqCst);
        let set_msg = SET_PLAYING_MSG.load(Ordering::SeqCst);
        if created != 0 && msg == created {
            // The taskbar button (re)appeared (first show, Explorer restart): add the buttons again.
            ADDED.store(false, Ordering::SeqCst);
            add_buttons(h);
        } else if set_msg != 0 && msg == set_msg {
            update_play(h);
            return 0;
        } else if msg == WM_TIMER && wparam == RETRY_TIMER {
            unsafe { KillTimer(h, RETRY_TIMER) };
            if !ADDED.load(Ordering::SeqCst) {
                add_buttons(h);
            }
            return 0;
        } else if msg == WM_COMMAND && ((wparam >> 16) & 0xffff) as u32 == THBN_CLICKED {
            let action = match (wparam & 0xffff) as u32 {
                ID_PREV => Some(ThumbAction::Previous),
                ID_PLAY => Some(ThumbAction::PlayPause),
                ID_NEXT => Some(ThumbAction::Next),
                _ => None,
            };
            if let Some(action) = action {
                if let Some(tx) = EVENTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let _ = tx.send(SystemEvent::Thumb(action));
                }
                return 0;
            }
        }
        unsafe { DefSubclassProc(h, msg, wparam, lparam) }
    }

    pub fn install(raw: isize, events: flume::Sender<SystemEvent>) {
        *EVENTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(events);
        let h = hwnd(raw);
        unsafe {
            // GPUI's UI thread normally has OLE up already; S_FALSE / RPC_E_CHANGED_MODE are fine.
            let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarButtonCreated").as_ptr()), Ordering::SeqCst);
            SET_PLAYING_MSG.store(RegisterWindowMessageW(wide("noxx-thumbbar-playing").as_ptr()), Ordering::SeqCst);
            SetWindowSubclass(h, Some(subclass), SUBCLASS_ID, 0);
            // The window may already have its taskbar button (no TaskbarButtonCreated then).
            SetTimer(h, RETRY_TIMER, 1500, None);
        }
    }

    pub fn set_playing(raw: isize, playing: bool) {
        if PLAYING.swap(playing, Ordering::SeqCst) == playing && ADDED.load(Ordering::SeqCst) {
            return;
        }
        let msg = SET_PLAYING_MSG.load(Ordering::SeqCst);
        if msg != 0 {
            unsafe { PostMessageW(hwnd(raw), msg, 0, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_have_ink() {
        for g in [Glyph::Prev, Glyph::Play, Glyph::Pause, Glyph::Next] {
            let px = glyph_pixels(g);
            assert_eq!(px.len(), (SIZE * SIZE * 4) as usize);
            let ink = px.chunks(4).filter(|p| p[3] > 128).count();
            assert!(ink > 40 && ink < 300, "{ink}");
        }
    }
}
