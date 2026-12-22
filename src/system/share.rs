//! The system's share sheet. noxx-android sets the hook (an `ACTION_SEND` chooser); the desktop
//! has none.

use std::sync::OnceLock;

type Share = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

static SHARE: OnceLock<Share> = OnceLock::new();

pub fn set(f: Share) {
    let _ = SHARE.set(f);
}

/// Offers `text` to the other apps. `None` where there is no share sheet.
pub fn text(text: &str) -> Option<Result<(), String>> {
    SHARE.get().map(|f| f(text))
}
