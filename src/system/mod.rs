//! OS integration for noxx, with no UI code: single instance, tray, OS media controls
//! (SMTC / MPRIS), system-wide hotkeys, the Windows taskbar thumbnail buttons, keep-awake,
//! window helpers (HWND, show/hide, remembered geometry), file dialogs and opening links.
//!
//! Port of `src-tauri/src/features/system.rs`, `thumbbar.rs` and the Tauri plugins
//! (single-instance, global-shortcut, window-state, dialog, opener).
//!
//! Wiring, from `main`:
//! ```ignore
//! let instance = match system::single_instance::acquire(&std::env::args().collect::<Vec<_>>(), !settings.multi_instance) {
//!     Ok(system::single_instance::Startup::Forwarded) => return,      // the running noxx got our args
//!     Ok(system::single_instance::Startup::Primary(g)) => Some(g),
//!     Ok(system::single_instance::Startup::Disabled) | Err(_) => None,
//! };
//! let (sys, events) = system::start(system::SystemConfig { instance, ..Default::default() });
//! // after the main window opens (UI thread):  sys.attach_window(system::window::hwnd_of(window));
//! // drain `events` in one cx.spawn loop and apply them to the player / window.
//! ```
//!
//! All real side effects (tray, single instance, hotkeys, media controls) are off when
//! `NOXX_DATA_DIR` is set (an isolated dev run), see [`is_real`].

pub mod back;
pub mod dialogs;
pub mod haptic;
pub mod share;
pub mod insets;
#[cfg(not(target_os = "android"))]
pub mod hotkeys;
#[cfg(target_os = "android")]
#[path = "hotkeys_android.rs"]
pub mod hotkeys;
pub mod autostart;
pub mod keepawake;
pub mod media;
pub mod paths;
pub mod single_instance;
pub mod thumbbar;
pub mod tray;
pub mod window;

#[cfg(windows)]
mod win;

use std::collections::BTreeMap;

pub use insets::get as insets;
use std::sync::{Arc, Mutex};

#[allow(unused_imports)]
pub use dialogs::open_url;
pub use media::{MediaAction, NowPlaying, PlaybackState};
pub use thumbbar::ThumbAction;
pub use tray::TrayAction;

/// Name used for the mutex / pipe / socket, the tray and the MPRIS bus name.
pub const APP_NAME: &str = "noxx";

/// Everything the OS tells the app. One channel, drained by the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum SystemEvent {
    /// A second launch handed over its arguments (file paths made absolute, `noxx://` links)
    /// and exited. Empty when it was started without arguments: just show the window.
    SecondInstance(Vec<String>),
    /// Tray icon click or tray menu item.
    Tray(TrayAction),
    /// OS media controls (SMTC on Windows, MPRIS on Linux), which also carry the hardware
    /// media keys.
    Media(MediaAction),
    /// A system-wide shortcut fired; the payload is the action id it was registered for
    /// (`playPause`, `next`, `showWindow`, ...).
    Hotkey(String),
    /// Taskbar thumbnail toolbar button (Windows).
    Thumb(ThumbAction),
}

/// What [`start`] turns on.
pub struct SystemConfig {
    /// Guard from [`single_instance::acquire`]; its forwarded arguments become
    /// [`SystemEvent::SecondInstance`].
    pub instance: Option<single_instance::InstanceGuard>,
    /// Tray icon with the Show/Hide, Play/Pause, Next, Previous, Quit menu.
    pub tray: bool,
    /// OS media controls ("mediaKeys" setting of the Tauri app, default on).
    pub media_controls: bool,
    /// The system-wide shortcut service (shortcuts themselves come from [`SystemHandle::set_hotkeys`]).
    pub hotkeys: bool,
}

impl Default for SystemConfig {
    fn default() -> Self {
        let real = is_real();
        // Android always sets NOXX_DATA_DIR (the app's private storage), and its media
        // session is the lock-screen / notification player, so it is always on there.
        let media_controls = real || cfg!(target_os = "android");
        Self { instance: None, tray: real, media_controls, hotkeys: real }
    }
}

/// False for an isolated dev run (`NOXX_DATA_DIR` set): no tray, no single instance,
/// no global hotkeys, no OS media session (gotcha 11 of the switcher port).
pub fn is_real() -> bool {
    std::env::var_os("NOXX_DATA_DIR").is_none()
}

/// Cheap to clone; every method may be called from any thread unless it says otherwise.
#[derive(Clone)]
pub struct SystemHandle {
    inner: Arc<Inner>,
}

struct Inner {
    tx: flume::Sender<SystemEvent>,
    tray: Mutex<Option<tray::Tray>>,
    media: Option<media::MediaService>,
    hotkeys: Option<hotkeys::HotkeyService>,
    /// The shortcut map last applied, so single actions can be added or removed.
    hotkey_map: Mutex<BTreeMap<String, String>>,
    keep_awake: keepawake::KeepAwake,
    hwnd: Mutex<Option<isize>>,
    _instance: Mutex<Option<single_instance::InstanceGuard>>,
}

/// Starts the services in `cfg` and returns the handle plus the event receiver.
/// Failures (no tray host, no D-Bus, ...) are logged and leave that piece off.
pub fn start(cfg: SystemConfig) -> (SystemHandle, flume::Receiver<SystemEvent>) {
    let (tx, rx) = flume::unbounded();
    let instance = cfg.instance.map(|mut g| {
        g.deliver_to(tx.clone());
        g
    });
    let tray = if cfg.tray {
        match tray::Tray::spawn(tx.clone()) {
            Ok(t) => Some(t),
            Err(e) => {
                log::warn!("[system] tray: {e}");
                None
            }
        }
    } else {
        None
    };
    let media = cfg.media_controls.then(|| media::MediaService::start(tx.clone()));
    let hotkeys = if cfg.hotkeys {
        match hotkeys::HotkeyService::start(tx.clone()) {
            Ok(h) => Some(h),
            Err(e) => {
                log::warn!("[system] hotkeys: {e}");
                None
            }
        }
    } else {
        None
    };
    let inner = Inner {
        tx,
        tray: Mutex::new(tray),
        media,
        hotkeys,
        hotkey_map: Mutex::new(BTreeMap::new()),
        keep_awake: keepawake::KeepAwake::default(),
        hwnd: Mutex::new(None),
        _instance: Mutex::new(instance),
    };
    (SystemHandle { inner: Arc::new(inner) }, rx)
}

impl SystemHandle {
    /// Hands over the main window (from [`window::hwnd_of`]). **UI thread only.**
    /// Windows: creates the SMTC session for this window and installs the taskbar thumbnail
    /// buttons. Elsewhere it only records the handle.
    pub fn attach_window(&self, hwnd: Option<isize>) {
        *self.inner.hwnd.lock().unwrap_or_else(|e| e.into_inner()) = hwnd;
        if let Some(m) = &self.inner.media {
            m.attach_window(hwnd);
        }
        if let Some(h) = hwnd {
            thumbbar::install(h, self.inner.tx.clone());
        }
        if let Some(t) = self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_main_window(hwnd);
        }
    }

    /// A sender into the event channel the app drains (the tray popup's buttons).
    pub fn sender(&self) -> flume::Sender<SystemEvent> {
        self.inner.tx.clone()
    }

    /// The main window's HWND, once attached.
    pub fn hwnd(&self) -> Option<isize> {
        *self.inner.hwnd.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Title / artist / album / cover / duration shown by the OS media overlay.
    pub fn set_now_playing(&self, np: NowPlaying) {
        if let Some(m) = &self.inner.media {
            m.set_now_playing(np);
        }
    }

    /// Playing / paused / stopped with the current position. Updates the media session,
    /// the thumbnail play/pause icon and the tray's Play/Pause label.
    pub fn set_playback(&self, state: PlaybackState) {
        let playing = matches!(state, PlaybackState::Playing { .. });
        if let Some(m) = &self.inner.media {
            m.set_playback(state);
        }
        self.set_playing(playing);
    }

    /// Only the play/pause icon on the thumbnail toolbar and the tray label.
    pub fn set_playing(&self, playing: bool) {
        if let Some(h) = self.hwnd() {
            thumbbar::set_playing(h, playing);
        }
        if let Some(t) = self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_playing(playing);
        }
    }

    /// Whether the current track is liked and shuffle is on (Android's player buttons).
    pub fn set_media_flags(&self, liked: bool, shuffle: bool) {
        if let Some(m) = &self.inner.media {
            m.set_flags(liked, shuffle);
        }
    }

    /// Nothing plays, but the next song is on its way (Android stays awake for it).
    pub fn set_media_loading(&self, on: bool) {
        if let Some(m) = &self.inner.media {
            m.set_loading(on);
        }
    }

    /// Turns the OS media session on or off ("mediaKeys" setting).
    pub fn set_media_enabled(&self, on: bool) {
        if let Some(m) = &self.inner.media {
            m.set_enabled(on);
        }
    }

    /// Replaces the system-wide shortcuts: action id -> accelerator in the UI's format
    /// (`"Ctrl+Alt+M"`, `"Ctrl+Shift+ArrowRight"`, `"Super+1"`). Empty values are skipped.
    /// Returns the ones that could not be registered, with the reason (the Tauri
    /// `system.global_keys` result `failed`).
    pub fn set_hotkeys(&self, map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut current = self.inner.hotkey_map.lock().unwrap_or_else(|e| e.into_inner());
        *current = map.clone();
        self.apply_hotkeys(&current)
    }

    /// Adds or rebinds one shortcut, keeping the others. `Err` carries the reason it could
    /// not be registered (bad accelerator, taken by another app or action, service off).
    pub fn register_hotkey(&self, action: &str, accelerator: &str) -> Result<(), String> {
        let mut current = self.inner.hotkey_map.lock().unwrap_or_else(|e| e.into_inner());
        current.insert(action.to_string(), accelerator.to_string());
        match self.apply_hotkeys(&current).remove(action) {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }

    /// Removes one shortcut, keeping the others.
    pub fn unregister_hotkey(&self, action: &str) {
        let mut current = self.inner.hotkey_map.lock().unwrap_or_else(|e| e.into_inner());
        if current.remove(action).is_some() {
            self.apply_hotkeys(&current);
        }
    }

    fn apply_hotkeys(&self, map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        match &self.inner.hotkeys {
            Some(h) => h.set(map),
            None => map
                .iter()
                .filter(|(_, v)| !v.is_empty())
                .map(|(k, _)| (k.clone(), "system-wide shortcuts are off".to_string()))
                .collect(),
        }
    }

    /// Keeps the display (and system) awake while `on`.
    pub fn set_keep_awake(&self, on: bool) {
        self.inner.keep_awake.set(on);
    }

    /// Tells the tray whether the window is visible, so its first item reads Show or Hide.
    pub fn set_window_visible(&self, visible: bool) {
        if let Some(t) = self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_window_visible(visible);
        }
    }

    /// Tray tooltip, e.g. "noxx · Artist – Title".
    pub fn set_tray_tooltip(&self, tip: &str) {
        if let Some(t) = self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_tooltip(tip);
        }
    }

    /// True when a tray icon is up (hide-to-tray needs one to come back from).
    pub fn has_tray(&self) -> bool {
        self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|t| t.is_up())
    }

    /// Like [`Self::has_tray`], or the icon still waits for the taskbar (starting at sign-in).
    pub fn expects_tray(&self) -> bool {
        self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Removes the tray icon and the media session and releases the instance lock.
    /// Call before quitting.
    pub fn shutdown(&self) {
        self.inner.tray.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(m) = &self.inner.media {
            m.shutdown();
        }
        if let Some(h) = &self.inner.hotkeys {
            self.inner.hotkey_map.lock().unwrap_or_else(|e| e.into_inner()).clear();
            h.set(&BTreeMap::new());
        }
        self.inner.keep_awake.set(false);
        self.inner._instance.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn off() -> SystemConfig {
        SystemConfig { instance: None, tray: false, media_controls: false, hotkeys: false }
    }

    #[test]
    fn handle_without_services_is_inert() {
        let (sys, rx) = start(off());
        assert!(!sys.has_tray());
        assert_eq!(sys.hwnd(), None);
        sys.set_playback(PlaybackState::Playing { position: None });
        sys.set_now_playing(NowPlaying::default());
        sys.set_window_visible(false);
        assert_eq!(sys.register_hotkey("playPause", "Ctrl+Alt+P"), Err("system-wide shortcuts are off".into()));
        sys.unregister_hotkey("playPause");
        let map = BTreeMap::from([("next".to_string(), "Ctrl+Alt+N".to_string()), ("prev".to_string(), String::new())]);
        assert_eq!(sys.set_hotkeys(&map).into_keys().collect::<Vec<_>>(), ["next"]);
        sys.shutdown();
        assert!(rx.try_recv().is_err());
    }
}
