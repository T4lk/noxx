//! A light haptic tick for touch actions (a long press opening a menu, a like, a swipe that
//! went through). noxx-android sets the hook (`View.performHapticFeedback` on the decor
//! view); nothing happens on the desktop.

use std::sync::OnceLock;

/// What the tick confirms; the platform picks the matching feedback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HapticKind {
    /// A long press opened a context menu.
    LongPress,
    /// A switch-like action flipped (like / unlike).
    Toggle,
    /// A swipe or drag passed its threshold and does its action.
    Confirm,
}

static HAPTIC: OnceLock<Box<dyn Fn(HapticKind) + Send + Sync>> = OnceLock::new();

pub fn set(f: Box<dyn Fn(HapticKind) + Send + Sync>) {
    let _ = HAPTIC.set(f);
}

/// Plays the tick for `kind`, where the platform has one.
pub fn tick(kind: HapticKind) {
    if let Some(f) = HAPTIC.get() {
        f(kind);
    }
}
