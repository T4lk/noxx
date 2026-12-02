#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod assets;
mod demo;
mod lyrics;
mod model;
mod motion;
mod palette;
mod queue;
mod theme;
mod ui;

use gpui_kit::*;
use std::borrow::Cow;
use std::rc::Rc;

#[allow(dead_code)]
mod system;

/// Window size until the backend restores the saved one.
const DEFAULT_W: f32 = 1280.0;
const DEFAULT_H: f32 = 820.0;
/// tauri.conf.json `minWidth`/`minHeight`.
const MIN_W: f32 = 900.0;
const MIN_H: f32 = 600.0;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx| {
        if let Err(e) = cx
            .text_system()
            .add_fonts(assets::INTER.iter().map(|b| Cow::Borrowed(*b)).collect())
        {
            log::warn!("could not load Inter: {e:#}");
        }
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

        // The demo backend is the default until noxx-core is wired in.
        let backend: Rc<dyn app_state::Backend> = Rc::new(demo::DemoBackend::new());
        let state = cx.new(|cx| app_state::AppState::new(backend, cx));

        // TODO(system): restore the saved bounds (visible on a current display).
        let bounds = Bounds::centered(None, size(px(DEFAULT_W), px(DEFAULT_H)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("noxx".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_min_size: Some(size(px(MIN_W), px(MIN_H))),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("noxx".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            let state = state.clone();
            cx.new(|cx| {
                let mut app = ui::NoxxApp::new(state, window, cx);
                app.apply_demo(window, cx);
                app
            })
        })
        .expect("failed to open the window");
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
