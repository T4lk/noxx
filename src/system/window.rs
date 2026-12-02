//! Window plumbing GPUI has no API for: the HWND, hide / show / restore / focus (Windows),
//! and the remembered size and position.
//!
//! Win32 calls that change visibility re-enter GPUI's window handlers, which need the `App`
//! unborrowed, so [`show`] / [`hide`] defer them by ~1 ms (switcher gotcha 1). GPUI has no
//! hide on Linux: there [`hide`] minimizes and [`show`] activates.
//!
//! Geometry is kept where tauri-plugin-window-state kept it, `.window-state.json` in the
//! Tauri config dir, under the `main` label, in physical pixels, so an existing install opens
//! at its old size and place. A `scale` field is added (the plugin ignores unknown fields) so
//! the logical bounds GPUI wants can be computed before the window exists.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const STATE_FILE: &str = ".window-state.json";
pub const MAIN_LABEL: &str = "main";

/// The Win32 HWND of a GPUI window; `None` on other platforms.
pub fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Runs `f` on the UI thread ~1 ms later, outside the current update.
pub fn defer(cx: &gpui_kit::App, f: impl FnOnce() + 'static) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(1)).await;
        f();
    })
    .detach();
}

/// Show, un-minimize and focus (tray "Show", second instance, `showWindow` hotkey).
pub fn show(window: &gpui_kit::Window, cx: &gpui_kit::App) {
    match hwnd_of(window) {
        Some(h) => defer(cx, move || show_and_focus(h)),
        None => window.activate_window(),
    }
}

/// Hide to the tray (Windows) or minimize (elsewhere: GPUI can't hide a window there).
pub fn hide(window: &gpui_kit::Window, cx: &gpui_kit::App) {
    match hwnd_of(window) {
        Some(h) => defer(cx, move || hide_hwnd(h)),
        None => window.minimize_window(),
    }
}

#[cfg(windows)]
mod win32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };

    use super::super::win::hwnd;

    pub fn hide_hwnd(h: isize) {
        unsafe { ShowWindow(hwnd(h), SW_HIDE) };
    }
    pub fn show_and_focus(h: isize) {
        unsafe {
            ShowWindow(hwnd(h), SW_SHOW);
            if IsIconic(hwnd(h)) != 0 {
                ShowWindow(hwnd(h), SW_RESTORE);
            }
            SetForegroundWindow(hwnd(h));
        }
    }
    pub fn minimize(h: isize) {
        unsafe { ShowWindow(hwnd(h), SW_MINIMIZE) };
    }
    pub fn restore(h: isize) {
        unsafe { ShowWindow(hwnd(h), SW_RESTORE) };
    }
    pub fn is_visible(h: isize) -> bool {
        unsafe { IsWindowVisible(hwnd(h)) != 0 }
    }
    pub fn is_minimized(h: isize) -> bool {
        unsafe { IsIconic(hwnd(h)) != 0 }
    }
}

#[cfg(not(windows))]
mod win32 {
    pub fn hide_hwnd(_: isize) {}
    pub fn show_and_focus(_: isize) {}
    pub fn minimize(_: isize) {}
    pub fn restore(_: isize) {}
    pub fn is_visible(_: isize) -> bool {
        true
    }
    pub fn is_minimized(_: isize) -> bool {
        false
    }
}

/// Raw Win32 calls (no-ops off Windows). Call them deferred (see [`defer`]) from GPUI code.
#[allow(unused_imports)]
pub use win32::{hide_hwnd, is_minimized, is_visible, minimize, restore, show_and_focus};

/// One window's entry in `.window-state.json` (tauri-plugin-window-state v2 fields, physical px).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub prev_x: i32,
    pub prev_y: i32,
    pub maximized: bool,
    pub visible: bool,
    pub decorated: bool,
    pub fullscreen: bool,
    /// Display scale when saved (noxx addition; 1.0 for files written by the Tauri app).
    pub scale: f32,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self { width: 0, height: 0, x: 0, y: 0, prev_x: 0, prev_y: 0, maximized: false, visible: true, decorated: false, fullscreen: false, scale: 1.0 }
    }
}

impl WindowGeometry {
    /// From logical bounds (what GPUI reports) at `scale`.
    pub fn from_logical(x: f32, y: f32, w: f32, h: f32, scale: f32, maximized: bool) -> Self {
        let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let (x, y) = ((x * s).round() as i32, (y * s).round() as i32);
        Self {
            width: (w * s).round().max(0.0) as u32,
            height: (h * s).round().max(0.0) as u32,
            x,
            y,
            prev_x: x,
            prev_y: y,
            maximized,
            scale: s,
            ..Default::default()
        }
    }

    /// `(x, y, width, height)` in logical pixels.
    pub fn to_logical(&self) -> (f32, f32, f32, f32) {
        let s = if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 };
        (self.x as f32 / s, self.y as f32 / s, self.width as f32 / s, self.height as f32 / s)
    }

    /// Big enough and not absurdly far off-screen.
    pub fn sane(&self) -> bool {
        self.width >= 400 && self.height >= 300 && self.x > -20_000 && self.y > -20_000 && self.x < 100_000 && self.y < 100_000
    }

    /// True when a 120x40 piece of the title area is on one of `monitors` (`x, y, w, h`, same
    /// units as the geometry), so a window saved on an unplugged screen opens centred instead.
    pub fn visible_on(&self, monitors: &[(f32, f32, f32, f32)]) -> bool {
        let (x, y, _, _) = self.to_logical();
        let (cx, cy) = (x + 60.0, y + 20.0);
        monitors.iter().any(|&(mx, my, mw, mh)| cx >= mx && cy >= my && cx < mx + mw && cy < my + mh)
    }

    /// GPUI bounds to open the window with (restore bounds when maximized).
    pub fn window_bounds(&self) -> gpui_kit::WindowBounds {
        use gpui_kit::{Bounds, point, px, size};
        let (x, y, w, h) = self.to_logical();
        let b = Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
        if self.maximized { gpui_kit::WindowBounds::Maximized(b) } else { gpui_kit::WindowBounds::Windowed(b) }
    }

    /// From an open GPUI window. Maximized/fullscreen windows report their restore bounds.
    pub fn of_window(window: &gpui_kit::Window) -> Self {
        let (b, maximized, fullscreen) = match window.window_bounds() {
            gpui_kit::WindowBounds::Windowed(b) => (b, false, false),
            gpui_kit::WindowBounds::Maximized(b) => (b, true, false),
            gpui_kit::WindowBounds::Fullscreen(b) => (b, false, true),
        };
        let f = |p: gpui_kit::Pixels| f32::from(p);
        let mut g = Self::from_logical(f(b.origin.x), f(b.origin.y), f(b.size.width), f(b.size.height), window.scale_factor(), maximized);
        g.fullscreen = fullscreen;
        g
    }
}

/// `<Tauri config dir>/.window-state.json` (see `paths::config_dir`).
pub fn state_file() -> Option<PathBuf> {
    super::paths::config_dir().map(|d| d.join(STATE_FILE))
}

/// The saved geometry of `label`, if present and sane.
pub fn load_geometry(file: &Path, label: &str) -> Option<WindowGeometry> {
    let all: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let g: WindowGeometry = serde_json::from_value(all.get(label)?.clone()).ok()?;
    g.sane().then_some(g)
}

/// Stores `label`'s geometry, keeping the other windows' entries.
pub fn save_geometry(file: &Path, label: &str, g: &WindowGeometry) -> std::io::Result<()> {
    let mut all: BTreeMap<String, serde_json::Value> =
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut g = *g;
    if g.maximized || g.fullscreen {
        // Like the plugin: keep the last windowed size and place to restore to.
        if let Some(prev) = all.get(label).and_then(|v| serde_json::from_value::<WindowGeometry>(v.clone()).ok()).filter(|p| p.sane()) {
            (g.width, g.height, g.x, g.y, g.prev_x, g.prev_y, g.scale) = (prev.width, prev.height, prev.x, prev.y, prev.prev_x, prev.prev_y, prev.scale);
        }
    }
    all.insert(label.to_string(), serde_json::to_value(g).map_err(std::io::Error::other)?);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    super::paths::write_atomic(file, &serde_json::to_vec_pretty(&all).map_err(std::io::Error::other)?)
}

/// Saves a second after the last move or resize (system.rs `save_window_state_soon`): noxx
/// usually goes to the tray and may be ended by a shutdown rather than a clean exit.
#[derive(Clone)]
pub struct GeometrySaver {
    file: Arc<PathBuf>,
    label: Arc<str>,
    generation: Arc<AtomicU64>,
    delay: Duration,
}

impl GeometrySaver {
    pub fn new(file: PathBuf, label: &str) -> Self {
        Self { file: Arc::new(file), label: label.into(), generation: Arc::new(AtomicU64::new(0)), delay: Duration::from_secs(1) }
    }

    /// For the main window at the Tauri location; `None` without a config dir.
    pub fn main() -> Option<Self> {
        state_file().map(|f| Self::new(f, MAIN_LABEL))
    }

    /// Saves `g` after the delay unless another call comes first. Skip minimized windows.
    pub fn save_soon(&self, g: WindowGeometry) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        let _ = std::thread::Builder::new().name("noxx-geometry".into()).spawn(move || {
            std::thread::sleep(this.delay);
            if this.generation.load(Ordering::SeqCst) == generation {
                this.save_now(&g);
            }
        });
    }

    /// Saves immediately (window closing / app quitting).
    pub fn save_now(&self, g: &WindowGeometry) {
        if let Err(e) = save_geometry(&self.file, &self.label, g) {
            log::warn!("[system] window state: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tauri_plugin_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(STATE_FILE);
        std::fs::write(
            &f,
            r#"{"main":{"width":1500,"height":900,"x":200,"y":120,"prev_x":200,"prev_y":120,"maximized":false,"visible":true,"decorated":false,"fullscreen":false},
               "mini":{"width":430,"height":144,"x":0,"y":0}}"#,
        )
        .unwrap();
        let g = load_geometry(&f, MAIN_LABEL).unwrap();
        assert_eq!((g.width, g.height, g.x, g.y, g.scale), (1500, 900, 200, 120, 1.0));
        assert!(load_geometry(&f, "mini").is_none(), "too small to be sane");
        assert!(load_geometry(&f, "nope").is_none());
    }

    #[test]
    fn save_round_trip_keeps_others_and_restore_size() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("sub").join(STATE_FILE);
        let g = WindowGeometry::from_logical(100.0, 50.0, 1200.0, 800.0, 1.5, false);
        assert_eq!((g.x, g.y, g.width, g.height), (150, 75, 1800, 1200));
        save_geometry(&f, "other", &WindowGeometry::from_logical(0.0, 0.0, 500.0, 400.0, 1.0, false)).unwrap();
        save_geometry(&f, MAIN_LABEL, &g).unwrap();
        let back = load_geometry(&f, MAIN_LABEL).unwrap();
        assert_eq!(back, g);
        assert_eq!(back.to_logical(), (100.0, 50.0, 1200.0, 800.0));
        // Maximized: the flag is stored, the windowed size stays for restoring.
        save_geometry(&f, MAIN_LABEL, &WindowGeometry::from_logical(0.0, 0.0, 2560.0, 1400.0, 1.5, true)).unwrap();
        let max = load_geometry(&f, MAIN_LABEL).unwrap();
        assert!(max.maximized);
        assert_eq!((max.width, max.height, max.x), (1800, 1200, 150));
        assert!(load_geometry(&f, "other").is_some());
    }

    #[test]
    fn visibility_check() {
        let g = WindowGeometry::from_logical(3000.0, 100.0, 1200.0, 800.0, 1.0, false);
        assert!(!g.visible_on(&[(0.0, 0.0, 1920.0, 1080.0)]));
        assert!(g.visible_on(&[(0.0, 0.0, 1920.0, 1080.0), (1920.0, 0.0, 2560.0, 1440.0)]));
    }

    #[test]
    fn debounced_save_writes_last() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(STATE_FILE);
        let mut s = GeometrySaver::new(f.clone(), MAIN_LABEL);
        s.delay = Duration::from_millis(50);
        s.save_soon(WindowGeometry::from_logical(0.0, 0.0, 800.0, 600.0, 1.0, false));
        s.save_soon(WindowGeometry::from_logical(0.0, 0.0, 900.0, 700.0, 1.0, false));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(load_geometry(&f, MAIN_LABEL).unwrap().width, 900);
    }
}
