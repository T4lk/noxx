//! Android's Back on the first page: the app goes to the background (the music keeps
//! playing) instead of the activity finishing, which ends the process. noxx-android sets
//! the hook (`Activity.moveTaskToBack`); nothing happens on the desktop.

use std::sync::OnceLock;

static TO_BACKGROUND: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn set_to_background(f: Box<dyn Fn() + Send + Sync>) {
    let _ = TO_BACKGROUND.set(f);
}

pub fn to_background() {
    if let Some(f) = TO_BACKGROUND.get() {
        f();
    }
}
