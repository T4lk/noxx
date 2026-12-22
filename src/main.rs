// No console window, in test (debug) builds too; logs: RUST_LOG + a terminal run.
#![windows_subsystem = "windows"]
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

/// Window size until the backend restores the saved one.
const DEFAULT_W: f32 = 1280.0;
const DEFAULT_H: f32 = 820.0;
/// tauri.conf.json `minWidth`/`minHeight`.
const MIN_W: f32 = 900.0;
const MIN_H: f32 = 600.0;

fn main() {
    crashlog::init();

    // A second launch hands its arguments to the running noxx and exits.
    let argv: Vec<String> = std::env::args().collect();
    // `--tray` (Start with Windows, in the tray): no window opens.
    let wants_tray = system::autostart::wants_tray(&argv) && system::is_real();
    let single = !system::paths::early_multi_instance();
    let instance = match system::single_instance::acquire(&argv, single) {
        Ok(system::single_instance::Startup::Forwarded) => return,
        Ok(system::single_instance::Startup::Primary(g)) => Some(g),
        Ok(system::single_instance::Startup::Disabled) => None,
        Err(e) => {
            log::warn!("single instance: {e}");
            None
        }
    };

    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx| {
        if let Err(e) = cx
            .text_system()
            .add_fonts(assets::INTER.iter().map(|b| Cow::Borrowed(*b)).collect())
        {
            log::warn!("could not load Inter: {e:#}");
        }
        cx.set_http_client(http::ImageClient::new());
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        {
            // Components (Input etc.) use the theme font/colours: align them.
            use crate::theme::{ACCENT, MUTE, TEXT, c};
            let t = gpui_kit::component::Theme::global_mut(cx);
            t.font_family = assets::INTER_FAMILY.into();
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

        // The saved window size and place, when it is still on a connected display.
        let saver = system::window::GeometrySaver::main();
        let saved = system::window::state_file()
            .and_then(|f| system::window::load_geometry(&f, system::window::MAIN_LABEL))
            .filter(|g| g.sane());
        let (mut window_bounds, display_id) = system::window::initial_bounds(saved, cx)
            .unwrap_or_else(|| (WindowBounds::Windowed(Bounds::centered(None, size(px(DEFAULT_W), px(DEFAULT_H)), cx)), None));
        // Only with a tray icon to bring the window back from (it may still be on its way). A
        // real hidden window is Windows-only; elsewhere it opens and minimizes.
        let start_hidden = wants_tray && sys.expects_tray();
        let hidden_window = start_hidden && cfg!(windows);
        if hidden_window {
            if let WindowBounds::Maximized(b) = window_bounds {
                // GPUI maximizes only a window it shows itself: the first show does it.
                system::window::maximize_on_first_show();
                window_bounds = WindowBounds::Windowed(b);
            }
        }
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("noxx".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_min_size: Some(size(px(MIN_W), px(MIN_H))),
            window_decorations: Some(WindowDecorations::Client),
            display_id,
            app_id: Some("noxx".into()),
            show: !hidden_window,
            focus: !hidden_window,
            ..Default::default()
        };
        let (any_window, _root) = gpui_kit::open_window(options, cx, |window, cx| {
            let state = state.clone();
            let saver = saver.clone();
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
                app
            })
        })
        .expect("failed to open the window");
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
        os::wire(state.clone(), any_window, sys.clone(), sys_events, cx);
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
}
