//! The system bars (status bar, navigation / gesture bar) the window draws under, in
//! logical px. Android draws apps edge to edge from API 35 and gpui-mobile reports no safe
//! area, so noxx-android reads the real insets over JNI and stores them here; the compact
//! layout keeps its top bar and tab bar clear of them. Zero on the desktop.

use std::sync::atomic::{AtomicU32, Ordering};

static TOP: AtomicU32 = AtomicU32::new(0);
static BOTTOM: AtomicU32 = AtomicU32::new(0);
static KNOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets the insets (logical px, i.e. physical px / display density).
pub fn set(top: f32, bottom: f32) {
    TOP.store(top.max(0.0).to_bits(), Ordering::Relaxed);
    BOTTOM.store(bottom.max(0.0).to_bits(), Ordering::Relaxed);
    KNOWN.store(true, Ordering::Relaxed);
}

/// `(top, bottom)` in logical px. Before Android has reported them, a typical phone's
/// status bar and gesture bar, so nothing starts under them.
pub fn get() -> (f32, f32) {
    if KNOWN.load(Ordering::Relaxed) {
        (f32::from_bits(TOP.load(Ordering::Relaxed)), f32::from_bits(BOTTOM.load(Ordering::Relaxed)))
    } else if cfg!(target_os = "android") {
        (40.0, 24.0)
    } else {
        (0.0, 0.0)
    }
}
