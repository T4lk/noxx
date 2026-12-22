//! noxx: the app. `main.rs` runs it on the desktop, `crates/noxx-android` on Android.
#![recursion_limit = "256"]

mod app_state;
mod assets;
mod core_backend;
mod crashlog;
mod demo;
mod http;
mod imports;
mod integrations;
mod likes;
mod lyrics;
mod model;
mod motion;
mod os;
mod palette;
mod prefs_bridge;
mod queue;
mod theme;
mod ui;

use gpui_kit::*;
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

#[allow(dead_code)]
mod system;

/// The version of noxx: this crate's, wherever noxx says which version it is.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Window size until the backend restores the saved one.
const DEFAULT_W: f32 = 1280.0;
const DEFAULT_H: f32 = 820.0;
/// tauri.conf.json `minWidth`/`minHeight` (desktop windows; Android's is the screen).
#[cfg(not(target_os = "android"))]
const MIN_W: f32 = 900.0;
#[cfg(not(target_os = "android"))]
const MIN_H: f32 = 600.0;

/// The GPUI application for this platform. On Android gpui-mobile provides the platform
/// (`jni::init_platform` must have run first, from `android_main`).
#[cfg(not(target_os = "android"))]
fn application() -> gpui_kit::Application {
    gpui_kit::application()
}

#[cfg(target_os = "android")]
fn application() -> gpui_kit::Application {
    let shared = gpui_mobile::android::jni::shared_platform().expect("Android platform not initialised");
    gpui_kit::Application::with_platform(shared.into_rc())
}

/// The system bars the window draws under, in logical px (status bar on top, navigation /
/// gesture bar at the bottom). `noxx-android` reports them; the compact layout keeps clear.
pub fn set_system_insets(top: f32, bottom: f32) {
    system::insets::set(top, bottom);
}

/// Hooks for what the platform does instead of the desktop's services: how links open
/// (`set_url_opener`) and the in-app sign-in page (`set_web_login`). `noxx-android` sets them
/// in `android_main`, before [`run`].
pub use noxx_core::platform;

/// The lock-screen / notification media session: `noxx-android` installs the Java bridge
/// (`android_media::set_sink`) and reports its buttons (`android_media::action`).
#[cfg(target_os = "android")]
pub use system::media::android as android_media;

/// What Android's Back on the first page does: `noxx-android` moves the task to the
/// background, so the music keeps playing.
pub fn set_back_to_background(f: Box<dyn Fn() + Send + Sync>) {
    system::back::set_to_background(f);
}

/// A light haptic tick for touch actions (long-press menus, likes, confirmed swipes):
/// `noxx-android` plays it with `View.performHapticFeedback`; the desktop has none.
pub use system::haptic::HapticKind;

pub fn set_haptic(f: Box<dyn Fn(HapticKind) + Send + Sync>) {
    system::haptic::set(f);
}

/// The share sheet ("Share log"): `noxx-android` opens Android's chooser with the text.
#[cfg(target_os = "android")]
pub fn set_share_text(f: Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>) {
    system::share::set(f);
}

/// Starts logging to `logcat` and `noxx.log`. Call it once `NOXX_DATA_DIR` is set.
#[cfg(target_os = "android")]
pub fn start_logging(logcat: Box<dyn log::Log>) {
    crashlog::start_android(logcat);
}

/// Keeps the screen on while "Keep awake" holds (music plays): `noxx-android` sets the
/// window's `FLAG_KEEP_SCREEN_ON`.
#[cfg(target_os = "android")]
pub fn set_keep_screen_on(f: Box<dyn Fn(bool) + Send + Sync>) {
    system::keepawake::set_screen_on_hook(f);
}

/// Runs noxx until it quits. On Android `noxx-android` calls it from `android_main`, after
/// setting up the platform, logcat and `NOXX_DATA_DIR`.
pub fn run() {
    crashlog::init();

    // A second launch hands its arguments to the running noxx and exits. Android keeps one
    // activity per app itself.
    #[cfg(target_os = "android")]
    let instance: Option<system::single_instance::InstanceGuard> = None;
    #[cfg(not(target_os = "android"))]
    let argv: Vec<String> = std::env::args().collect();
    // `--tray` (Start with Windows, in the tray): no window opens.
    #[cfg(not(target_os = "android"))]
    let wants_tray = system::autostart::wants_tray(&argv) && system::is_real();
    #[cfg(target_os = "android")]
    let wants_tray = false;
    #[cfg(not(target_os = "android"))]
    let single = !system::paths::early_multi_instance();
    #[cfg(not(target_os = "android"))]
    let instance = match system::single_instance::acquire(&argv, single) {
        Ok(system::single_instance::Startup::Forwarded) => return,
        Ok(system::single_instance::Startup::Primary(g)) => Some(g),
        Ok(system::single_instance::Startup::Disabled) => None,
        Err(e) => {
            log::warn!("single instance: {e}");
            None
        }
    };

    application().with_assets(assets::AppAssets).run(move |cx| {
        if let Err(e) = cx
            .text_system()
            .add_fonts(assets::INTER.iter().map(|b| Cow::Borrowed(*b)).collect())
        {
            log::warn!("could not load Inter: {e:#}");
        }
        // Before gpui_kit::init: its theme probes a missing font family, which panics
        // without a fallback-stack font (see assets::NOTO_SANS).
        #[cfg(target_os = "android")]
        if let Err(e) = cx.text_system().add_fonts(vec![Cow::Borrowed(assets::NOTO_SANS)]) {
            log::warn!("could not load Noto Sans: {e:#}");
        }
        cx.set_http_client(http::ImageClient::new());
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        {
            // Components (Input etc.) use the theme font/colours: align them.
            use crate::theme::{ACCENT, MUTE, TEXT, c};
            let t = gpui_kit::component::Theme::global_mut(cx);
            t.font_family = assets::INTER_FAMILY.into();
            // Android has none of gpui-component's Linux mono defaults (DejaVu/Noto/Liberation
            // Sans Mono); its probe would settle on the UI font. Droid Sans Mono is on every
            // Android and gpui-mobile loads it.
            if cfg!(target_os = "android") {
                t.mono_font_family = "Droid Sans Mono".into();
            }
            t.foreground = c(TEXT);
            t.muted_foreground = c(MUTE);
            t.caret = c(ACCENT);
            t.selection = c(ACCENT).opacity(0.28);
        }

        // The real backend unless NOXX_BACKEND=demo (or the core can't start).
        let mut core: Option<Arc<noxx_core::Core>> = None;
        let mut track_of: Option<prefs_bridge::TrackOf> = None;
        let backend: Rc<dyn app_state::Backend> = if std::env::var("NOXX_BACKEND").as_deref() == Ok("demo") {
            Rc::new(demo::DemoBackend::new())
        } else {
            match core_backend::CoreBackend::start() {
                Ok(b) => {
                    core = Some(b.core().clone());
                    let conv = b.conv();
                    track_of = Some(Arc::new(move |r| conv.track(r)));
                    Rc::new(b)
                }
                Err(e) => {
                    log::error!("noxx-core didn't start, using demo data: {e:#}");
                    Rc::new(demo::DemoBackend::new())
                }
            }
        };
        let state = cx.new(|cx| app_state::AppState::new(backend, cx));
        let (sys, sys_events) = system::start(system::SystemConfig { instance, ..Default::default() });

        // The saved window size and place, when it is still on a connected display. Android:
        // one full-screen window, nothing to keep.
        let saver = if cfg!(target_os = "android") { None } else { system::window::GeometrySaver::main() };
        let saved = system::window::state_file()
            .and_then(|f| system::window::load_geometry(&f, system::window::MAIN_LABEL))
            .filter(|g| g.sane());
        let (window_bounds, display_id) = system::window::initial_bounds(saved, cx)
            .unwrap_or_else(|| (WindowBounds::Windowed(Bounds::centered(None, size(px(DEFAULT_W), px(DEFAULT_H)), cx)), None));
        // Only with a tray icon to bring the window back from (it may still be on its way). A
        // real hidden window is Windows-only; elsewhere it opens and minimizes.
        let start_hidden = wants_tray && sys.expects_tray();
        let hidden_window = start_hidden && cfg!(windows);
        // NOXX_COMPACT=1: a phone-sized window, to work on the compact layout from a desktop.
        let phone = std::env::var("NOXX_COMPACT").is_ok_and(|v| v == "1");
        let (window_bounds, display_id) = if phone {
            (WindowBounds::Windowed(Bounds::centered(None, size(px(430.0), px(930.0)), cx)), None)
        } else {
            (window_bounds, display_id)
        };
        let window_bounds = match window_bounds {
            // GPUI maximizes only a window it shows itself: the first show does it.
            WindowBounds::Maximized(b) if hidden_window => {
                system::window::maximize_on_first_show();
                WindowBounds::Windowed(b)
            }
            b => b,
        };
        #[cfg(target_os = "android")]
        let options = {
            let _ = (window_bounds, display_id);
            WindowOptions { app_id: Some("noxx".into()), ..Default::default() }
        };
        #[cfg(not(target_os = "android"))]
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("noxx".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_min_size: Some(if phone { size(px(360.0), px(600.0)) } else { size(px(MIN_W), px(MIN_H)) }),
            window_decorations: Some(WindowDecorations::Client),
            display_id,
            // NOXX_APP_ID: another window class for test runs (screenshots on an offscreen
            // output), so compositor rules for them never catch the user's own noxx.
            app_id: Some(std::env::var("NOXX_APP_ID").unwrap_or_else(|_| "noxx".into()).into()),
            show: !hidden_window,
            focus: !hidden_window,
            ..Default::default()
        };
        // Opening a window is async since gpui-pre 0.3.16 (on Android it waits for the surface):
        // the rest of startup runs once it is there.
        let open = gpui_kit::open_window(options, cx, {
            let state = state.clone();
            let saver = saver.clone();
            move |window, cx| {
                cx.new(|cx| {
                    if let Some(saver) = saver {
                        cx.observe_window_bounds(window, move |_, window, _| {
                            if system::window::first_show_pending() {
                                return;
                            }
                            saver.save_soon(system::window::WindowGeometry::of_window(window));
                        })
                        .detach();
                    }
                    let mut app = ui::NoxxApp::new(state, window, cx);
                    app.apply_demo(window, cx);
                    app.open_start_route(cx);
                    app
                })
            }
        });
        cx.spawn(async move |cx| {
            let (any_window, root) = open.await.expect("failed to open the window");
            cx.update(|cx| {
                let _ = any_window.update(cx, |_, window, cx| {
                    sys.attach_window(system::window::hwnd_of(window));
                    if start_hidden {
                        if !hidden_window {
                            system::window::hide(window, cx);
                        }
                        sys.set_window_visible(false);
                    }
                    // Close to the tray when there is one and the setting is on.
                    let (sys, state) = (sys.clone(), state.clone());
                    window.on_window_should_close(cx, move |window, cx| {
                        if sys.has_tray() && state.read(cx).prefs.tray_on_close {
                            system::window::hide(window, cx);
                            sys.set_window_visible(false);
                            false
                        } else {
                            true
                        }
                    });
                });
                let show_now_playing: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
                    root.update(cx, |app, cx| app.go(ui::Route::NowPlaying, cx));
                });
                os::wire(state.clone(), any_window, sys.clone(), sys_events, show_now_playing, cx);
                {
                    // The mini player's "Open noxx" brings this window back like the tray does.
                    let sys = sys.clone();
                    ui::mini::init(
                        state.clone(),
                        any_window,
                        move |cx| {
                            let _ = any_window.update(cx, |_, window, cx| system::window::show(window, cx));
                            sys.set_window_visible(true);
                        },
                        cx,
                    );
                }
                // Saved player state (volume, queue, position...) and the Discord status.
                if let (Some(core), Some(track_of)) = (&core, track_of) {
                    prefs_bridge::wire(state.clone(), core.clone(), track_of, cx);
                }
                {
                    // Start with Windows keeps pointing at this noxx when it was moved.
                    let p = &state.read(cx).prefs;
                    system::autostart::repair(p.start_with_windows, p.start_in_tray);
                }
                cx.on_app_quit(move |cx| {
                    ui::mini::close(cx);
                    if let Some(saver) = saver.as_ref().filter(|_| !system::window::first_show_pending()) {
                        let _ = any_window.update(cx, |_, window, _| saver.save_now(&system::window::WindowGeometry::of_window(window)));
                    }
                    sys.shutdown();
                    if let Some(core) = &core {
                        core.shutdown();
                    }
                    async {}
                })
                .detach();
                // Closing the main window quits (the mini player alone doesn't keep noxx running);
                // closing the mini player never does.
                let main_id = any_window.window_id();
                cx.on_window_closed(move |cx, id| {
                    if id == main_id || cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                if !start_hidden {
                    cx.activate(true);
                }
            });
        })
        .detach();
    });
}
