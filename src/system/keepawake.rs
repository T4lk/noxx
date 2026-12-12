//! Keep the display (and system) awake while music plays (system.rs `keep_awake`).
//! Uses the `keepawake` crate: `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED |
//! ES_DISPLAY_REQUIRED)` on Windows, `org.freedesktop.ScreenSaver.Inhibit` (+ logind idle
//! inhibit) on Linux, IOKit assertions on macOS. On Android the window's `FLAG_KEEP_SCREEN_ON`
//! (noxx-android's hook, [`set_screen_on_hook`]).
//!
//! On Windows the request lasts only while the calling thread lives, so one parked thread
//! owns the guard; dropping its sender ends the request (same trick as the Tauri app).

use std::sync::Mutex;
use std::sync::mpsc;

/// Android: keeps the screen on (the window's `FLAG_KEEP_SCREEN_ON`); noxx-android sets it.
#[cfg(target_os = "android")]
static SCREEN_ON: std::sync::OnceLock<Box<dyn Fn(bool) + Send + Sync>> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub fn set_screen_on_hook(f: Box<dyn Fn(bool) + Send + Sync>) {
    let _ = SCREEN_ON.set(f);
}

#[cfg(target_os = "android")]
fn screen_on(on: bool) {
    if let Some(f) = SCREEN_ON.get() {
        f(on);
    }
}

#[derive(Default)]
pub struct KeepAwake {
    holder: Mutex<Option<mpsc::Sender<()>>>,
}

impl KeepAwake {
    pub fn set(&self, on: bool) {
        let mut holder = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        if on == holder.is_some() {
            return;
        }
        if !on {
            holder.take(); // the thread wakes, drops the guard and exits
            #[cfg(target_os = "android")]
            screen_on(false);
            return;
        }
        // Android: the window keeps the screen on (the playback service holds the CPU);
        // only the on/off state is kept here.
        #[cfg(target_os = "android")]
        {
            screen_on(true);
            *holder = Some(mpsc::channel::<()>().0);
        }
        #[cfg(not(target_os = "android"))]
        Self::spawn_guard(&mut holder);
    }

    #[cfg(not(target_os = "android"))]
    fn spawn_guard(holder: &mut Option<mpsc::Sender<()>>) {
        let (tx, rx) = mpsc::channel::<()>();
        let spawned = std::thread::Builder::new().name("noxx-keepawake".into()).spawn(move || {
            let build = |idle: bool| {
                keepawake::Builder::default()
                    .display(true)
                    .idle(idle)
                    .reason("Playing music")
                    .app_name("noxx")
                    .app_reverse_domain(super::paths::IDENTIFIER)
                    .create()
            };
            // Linux: logind's idle inhibitor may be refused; the screensaver one is what matters.
            let guard = match build(true).or_else(|_| build(false)) {
                Ok(g) => Some(g),
                Err(e) => {
                    log::warn!("[system] keep awake: {e}");
                    None
                }
            };
            let _ = rx.recv();
            drop(guard);
        });
        if spawned.is_ok() {
            *holder = Some(tx);
        }
    }

    pub fn is_on(&self) -> bool {
        self.holder.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}
