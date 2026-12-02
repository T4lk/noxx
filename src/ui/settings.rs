//! Settings: the tab list on the left, grouped rows on the right, every row
//! bound to [`Prefs`] (docs/port/ui.md §5). The Sound tab lives in `sound.rs`.

use super::widgets::{Kind, page_title, scrollbar};
use super::{Cmd, Layout, NoxxApp, Route, SettingsTab};
use crate::assets::icon;
use crate::model::*;
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::rc::Rc;

pub const TABS: [(SettingsTab, &str, IconName); 10] = [
    (SettingsTab::Interface, "Interface", IconName::LayoutDashboard),
    (SettingsTab::Theme, "Theme", IconName::Palette),
    (SettingsTab::Banners, "Banners", IconName::Image),
    (SettingsTab::Tracks, "Tracks", IconName::Music2),
    (SettingsTab::Sound, "Sound", IconName::SlidersHorizontal),
    (SettingsTab::Integrations, "Integrations", IconName::Plug),
    (SettingsTab::Storage, "Storage", IconName::HardDrive),
    (SettingsTab::Advanced, "Advanced", IconName::Zap),
    (SettingsTab::About, "About", IconName::Info),
    (SettingsTab::CustomThemes, "Custom themes", IconName::Brush),
];

pub type Get<T> = fn(&Prefs) -> T;
pub type Set<T> = fn(&mut Prefs, T);

/// "84%", "24px", "1.25x" …
fn pct(v: f32) -> String {
    format!("{v:.0}%")
}

impl NoxxApp {
    pub fn set_prefs(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Prefs)) {
        self.state.update(cx, |s, cx| s.update_prefs(cx, f));
    }

    // ------------------------------------------------------------ rows

    /// A titled group card (look-noxx: radius 12, raised, separators).
    pub fn group(&self, title: &str, rows: Vec<AnyElement>) -> AnyElement {
        let n = rows.len();
        let mut card = div().rounded(rx(12.0)).bg(c(RAISED)).flex().flex_col();
        for (i, r) in rows.into_iter().enumerate() {
            card = card.child(
                div()
                    .px(px(16.0))
                    .py(px(13.0))
                    .when(i + 1 < n, |d| d.border_b_1().border_color(ca(SEP)))
                    .child(r),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .when(!title.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(tx(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(DIM))
                        .child(title.to_string()),
                )
            })
            .child(card)
            .into_any_element()
    }

    /// Title (+ description) on the left, a control on the right.
    pub fn row(&self, title: &str, desc: Option<&str>, control: AnyElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                    .children(desc.map(|d| {
                        div()
                            .text_size(tx(12.5))
                            .line_height(tx(18.0))
                            .text_color(c(DIM))
                            .child(d.to_string())
                    })),
            )
            .child(control)
            .into_any_element()
    }

    pub fn toggle_row(&mut self, key: &str, title: &str, desc: Option<&str>, get: Get<bool>, set: Set<bool>, cx: &mut Context<Self>) -> AnyElement {
        let on = get(&self.state.read(cx).prefs);
        let sw = div()
            .id(SharedString::from(format!("{key}-sw")))
            .cursor_pointer()
            .child(self.toggle(key, on))
            .on_click(cx.listener(move |this, _, _, cx| this.set_prefs(cx, |p| set(p, !on))));
        let el = self.row(title, desc, sw.into_any_element());
        div()
            .id(SharedString::from(format!("{key}-row")))
            .cursor_pointer()
            .child(el)
            .on_click(cx.listener(move |this, _, _, cx| this.set_prefs(cx, |p| set(p, !on))))
            .into_any_element()
    }

    /// A slider row: title and value on top, the slider, end labels, text.
    #[allow(clippy::too_many_arguments)]
    pub fn slider_row(
        &mut self,
        key: &str,
        title: &str,
        desc: Option<&str>,
        ends: Option<(&str, &str)>,
        range: (f32, f32, f32),
        reset: f32,
        get: Get<f32>,
        set: Set<f32>,
        fmt: fn(f32) -> String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let v = get(&self.state.read(cx).prefs);
        let (lo, hi, step) = range;
        let slider = self.slider(key, v, lo, hi, step, Some(reset), None, move |this, v, cx| this.set_prefs(cx, |p| set(p, v)), cx);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                    .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(fmt(v))),
            )
            .child(slider)
            .children(ends.map(|(a, b)| {
                div()
                    .flex()
                    .justify_between()
                    .text_size(tx(11.5))
                    .text_color(c(MUTE))
                    .child(a.to_string())
                    .child(b.to_string())
            }))
            .children(desc.map(|d| div().text_size(tx(12.5)).line_height(tx(18.0)).text_color(c(DIM)).child(d.to_string())))
            .into_any_element()
    }

    pub fn seg_row<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        title: &str,
        desc: Option<&str>,
        options: &[(T, &'static str)],
        get: Get<T>,
        set: Set<T>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cur = get(&self.state.read(cx).prefs);
        let seg = self.segmented(key, options, cur, move |this, v, _, cx| this.set_prefs(cx, |p| set(p, v)), cx);
        self.row(title, desc, seg.into_any_element())
    }

    /// A row with a button.
    pub fn button_row(
        &mut self,
        key: &str,
        title: &str,
        desc: Option<&str>,
        label: &str,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let b = self
            .button(key.to_string(), None, Some(label.to_string().into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(move |this, _, w, cx| on(this, w, cx)));
        self.row(title, desc, b.into_any_element())
    }

    // ------------------------------------------------------------ page

    pub fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        if matches!(tab, SettingsTab::Storage | SettingsTab::Integrations | SettingsTab::Sound) {
            self.state.update(cx, |s, cx| s.refresh_sys(cx));
        }
        if matches!(self.route, Route::Settings(_)) {
            // Switching tabs is not a history step.
            self.route = Route::Settings(tab);
            self.view_gen += 1;
            self.page_scroll.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
        } else {
            self.go(Route::Settings(tab), cx);
        }
        cx.notify();
    }

    pub(super) fn settings_view(&mut self, tab: SettingsTab, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.settings_tab = tab;
        if !self.state.read(cx).sys.loaded {
            let st = self.state.clone();
            cx.defer(move |cx| st.update(cx, |s, cx| s.refresh_sys(cx)));
        }
        let narrow = lay.main_w < 700.0;
        let mut nav = div().flex().gap(px(2.0)).when(!narrow, |d| d.flex_col().w(px(180.0)).flex_none());
        for (t, label, glyph) in TABS {
            let k = format!("set-tab-{label}");
            let on = t == tab;
            let hovered = self.is_hover(&k);
            let fg = if on || hovered { c(TEXT) } else { c(DIM) };
            let mut b = self
                .surface(k, if on { c(RAISED) } else { c(PANEL).opacity(0.0) }, if on { c(RAISED) } else { c(HOVER) }, c(HIGHEST), 10.0, cx)
                .h(px(40.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .cursor_pointer()
                .child(icon(glyph, 18.0, fg))
                .on_click(cx.listener(move |this, _, _, cx| this.set_settings_tab(t, cx)));
            if narrow {
                b = b.w(px(40.0)).justify_center().tooltip(super::widgets::tip(label));
            } else {
                b = b.px(px(12.0)).child(
                    div()
                        .text_size(tx(14.5))
                        .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(fg)
                        .child(label),
                );
            }
            nav = nav.child(b);
        }
        let body: Vec<AnyElement> = match tab {
            SettingsTab::Interface => self.interface_tab(cx),
            SettingsTab::Theme => self.theme_tab(cx),
            SettingsTab::Banners => self.banners_tab(cx),
            SettingsTab::Tracks => self.tracks_tab(cx),
            SettingsTab::Sound => self.sound_tab(lay, cx),
            SettingsTab::Integrations => self.integrations_tab(cx),
            SettingsTab::Storage => self.storage_tab(cx),
            SettingsTab::Advanced => self.advanced_tab(cx),
            SettingsTab::About => self.about_tab(window, cx),
            SettingsTab::CustomThemes => self.custom_themes_tab(cx),
        };
        let epoch = self.view_gen;
        let pane = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .children(body)
            .with_animation(("set-pane", epoch), motion::anim(motion::FADE_MS), |d, t| {
                d.opacity(t).mt(px(6.0 * (1.0 - t)))
            });
        let content = div()
            .px(px(28.0))
            .pt(px(24.0))
            .pb(px(40.0))
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(page_title("Settings"))
            .child(
                div()
                    .flex()
                    .when(narrow, |d| d.flex_col())
                    .gap(px(18.0))
                    .child(nav)
                    .child(pane),
            );
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("settings")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page_scroll)
                    .child(content),
            )
            .child(scrollbar(&self.page_scroll))
            .into_any_element()
    }

    // ------------------------------------------------------------ tabs

    fn interface_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let layout = vec![
            self.slider_row(
                "ui-scale",
                "UI scale",
                Some("Makes everything bigger or smaller."),
                Some(("80%", "130%")),
                (80.0, 130.0, 5.0),
                100.0,
                |p| p.ui_scale,
                |p, v| p.ui_scale = v,
                pct,
                cx,
            ),
            self.seg_row(
                "search-pos",
                "Position of the search bar",
                None,
                &[(SearchPos::Left, "Left"), (SearchPos::Middle, "Middle"), (SearchPos::Right, "Right")],
                |p| p.search_pos,
                |p, v| p.search_pos = v,
                cx,
            ),
            self.seg_row(
                "rail",
                "Side bar",
                Some("Wide shows Your Library in the side bar."),
                &[(RailMode::Icons, "Icons"), (RailMode::Normal, "Normal"), (RailMode::Wide, "Wide")],
                |p| p.rail,
                |p, v| p.rail = v,
                cx,
            ),
            self.toggle_row("no-hand", "No-hand cursor", Some("Keep the arrow cursor over buttons."), |p| p.no_hand_cursor, |p, v| p.no_hand_cursor = v, cx),
            self.toggle_row("m3-cover", "Shaped cover in the bottom bar", None, |p| p.m3_cover, |p, v| p.m3_cover = v, cx),
        ];
        let text = vec![
            self.slider_row("font-scale", "Font scale", None, Some(("80%", "130%")), (80.0, 130.0, 5.0), 100.0, |p| p.font_scale, |p, v| p.font_scale = v, pct, cx),
            self.slider_row("radius", "Corner radius", None, Some(("Square", "Round")), (0.0, 32.0, 4.0), 16.0, |p| p.radius, |p, v| p.radius = v, |v| format!("{v:.0}px"), cx),
            self.slider_row("ui-alpha", "Interface opacity", None, None, (20.0, 100.0, 1.0), 100.0, |p| p.ui_alpha, |p, v| p.ui_alpha = v, pct, cx),
            self.slider_row("text-alpha", "Text opacity", None, None, (1.0, 100.0, 1.0), 100.0, |p| p.text_alpha, |p, v| p.text_alpha = v, pct, cx),
        ];
        let playback = vec![
            self.toggle_row("autoplay", "Autoplay", Some("When a list ends, keep playing similar songs."), |p| p.autoplay, |p, v| p.autoplay = v, cx),
            self.toggle_row("search-hist", "Recent searches", None, |p| p.search_history, |p, v| p.search_history = v, cx),
            self.toggle_row("resume", "Resume where you left off", None, |p| p.resume_session, |p, v| p.resume_session = v, cx),
            self.seg_row(
                "sources",
                "Music sources",
                Some("Where radio and My Wave find songs."),
                &[(MusicSources::Both, "Both"), (MusicSources::SoundCloud, "SoundCloud"), (MusicSources::YouTube, "YouTube")],
                |p| p.music_sources,
                |p, v| p.music_sources = v,
                cx,
            ),
        ];
        let np = vec![
            self.seg_row("np-cover", "Cover", None, &[(NpCover::Large, "Large"), (NpCover::Shaped, "Shaped")], |p| p.np_cover, |p, v| p.np_cover = v, cx),
            self.toggle_row("np-tint", "Tint pages with the cover colour", None, |p| p.np_tint, |p, v| p.np_tint = v, cx),
            self.toggle_row("np-next", "Show up next", None, |p| p.np_show_next, |p, v| p.np_show_next = v, cx),
            self.toggle_row("np-artist", "Show about the artist", None, |p| p.np_show_artist, |p, v| p.np_show_artist = v, cx),
            self.toggle_row("np-credits", "Show credits", None, |p| p.np_show_credits, |p, v| p.np_show_credits = v, cx),
            self.toggle_row("np-glow", "Glow behind the cover", None, |p| p.np_glow, |p, v| p.np_glow = v, cx),
            self.slider_row("np-glow-k", "Glow intensity", None, None, (0.0, 100.0, 1.0), 60.0, |p| p.np_glow_intensity, |p, v| p.np_glow_intensity = v, pct, cx),
        ];
        let viz = vec![
            self.toggle_row("bar-wave", "Show wave visualizer in the bottom bar", None, |p| p.bar_wave, |p, v| p.bar_wave = v, cx),
            self.slider_row("viz-op", "Opacity", None, None, (10.0, 100.0, 1.0), 85.0, |p| p.viz_opacity, |p, v| p.viz_opacity = v, pct, cx),
            self.slider_row("viz-smooth", "Smoothness", None, None, (0.0, 95.0, 1.0), 70.0, |p| p.viz_smooth, |p, v| p.viz_smooth = v, pct, cx),
            self.slider_row("viz-sens", "Sensitivity", None, None, (30.0, 300.0, 5.0), 100.0, |p| p.viz_sens, |p, v| p.viz_sens = v, pct, cx),
            self.toggle_row("tvk-viz", "Visualizer in full karaoke mode", None, |p| p.tvk_viz, |p, v| p.tvk_viz = v, cx),
            self.toggle_row("tvk-viz-ly", "Visualizer with lyrics", None, |p| p.tvk_viz_lyrics, |p, v| p.tvk_viz_lyrics = v, cx),
        ];
        let mini = vec![
            self.seg_row(
                "mini-pos",
                "Position",
                None,
                &[(MiniPos::TopLeft, "Top left"), (MiniPos::TopCenter, "Top centre"), (MiniPos::TopRight, "Top right")],
                |p| p.mini_pos,
                |p, v| p.mini_pos = v,
                cx,
            ),
            self.seg_row("mini-cover", "Cover", None, &[(MiniCover::Record, "Record"), (MiniCover::Wavy, "Wavy")], |p| p.mini_cover, |p, v| p.mini_cover = v, cx),
            self.seg_row(
                "mini-viz",
                "Visualizer",
                None,
                &[(MiniViz::Bars, "Bars"), (MiniViz::Wave, "Wave"), (MiniViz::Dots, "Dots"), (MiniViz::Off, "Off")],
                |p| p.mini_viz,
                |p, v| p.mini_viz = v,
                cx,
            ),
            self.toggle_row("mini-min", "Show when minimized", None, |p| p.mini_on_minimize, |p, v| p.mini_on_minimize = v, cx),
        ];
        let perf = vec![self.toggle_row(
            "perf",
            "Performance mode",
            Some("Fewer animations and no glow. Use it if noxx feels slow on your PC."),
            |p| p.perf_mode,
            |p, v| p.perf_mode = v,
            cx,
        )];
        vec![
            self.group("Layout", layout),
            self.group("Text and shape", text),
            self.group("Playback", playback),
            self.group("Now playing", np),
            self.group("Visualizer and karaoke", viz),
            self.group("Mini player", mini),
            self.group("Performance", perf),
        ]
    }

    fn theme_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.state.read(cx).prefs.clone();
        // Accent swatches + hue.
        let mut sw = div().flex().flex_wrap().gap(px(10.0));
        for (name, hex) in crate::palette::SWATCHES {
            let on = p.accent == hex;
            sw = sw.child(
                div()
                    .id(SharedString::from(format!("sw-{name}")))
                    .size(px(30.0))
                    .rounded_full()
                    .bg(c(hex))
                    .cursor_pointer()
                    .when(on, |d| {
                        d.shadow(vec![BoxShadow {
                            color: c(TEXT),
                            offset: point(px(0.0), px(0.0)),
                            blur_radius: px(0.0),
                            spread_radius: px(2.0),
                            inset: false,
                        }])
                    })
                    .tooltip(super::widgets::tip(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_prefs(cx, |p| {
                            p.accent = hex;
                            if p.intensity < 8.0 {
                                p.intensity = 60.0;
                            }
                        })
                    })),
            );
        }
        let hue = crate::palette::hex_to_hsl(p.accent).0;
        let colour = vec![
            self.seg_row(
                "th-mode",
                "Theme mode",
                Some("Auto takes the colours from the playing cover."),
                &[(ThemeMode::Dark, "Dark"), (ThemeMode::Light, "Light"), (ThemeMode::Auto, "Auto (album)")],
                |p| p.theme_mode,
                |p, v| p.theme_mode = v,
                cx,
            ),
            {
                let choices = crate::palette::STYLES
                    .iter()
                    .map(|s| {
                        let key = s.0.to_string();
                        (s.1.to_string(), Cmd::Prefs(Rc::new(move |p: &mut Prefs| p.palette_style = key.clone())))
                    })
                    .collect();
                let cur = crate::palette::STYLES
                    .iter()
                    .find(|s| s.0 == p.palette_style)
                    .map(|s| s.1)
                    .unwrap_or("Classic")
                    .to_string();
                let dd = self.dropdown("th-style", cur, choices, 170.0, cx);
                self.row("Palette style", None, dd)
            },
            self.row("Accent colour", None, sw.into_any_element()),
            {
                let s = self.slider(
                    "th-hue",
                    hue,
                    0.0,
                    360.0,
                    1.0,
                    None,
                    None,
                    |this, v, cx| {
                        this.set_prefs(cx, |p| {
                            p.accent = crate::palette::hsl_to_hex(v, 55.0, 50.0);
                            if p.intensity < 8.0 {
                                p.intensity = 60.0;
                            }
                        })
                    },
                    cx,
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child("Hue"))
                            .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(format!("{hue:.0}°"))),
                    )
                    .child(s)
                    .into_any_element()
            },
            self.slider_row(
                "th-int",
                "Intensity",
                Some("0 is the black-and-white noxx look."),
                Some(("Black & white", "Vivid")),
                (0.0, 100.0, 1.0),
                0.0,
                |p| p.intensity,
                |p, v| p.intensity = v,
                pct,
                cx,
            ),
            self.slider_row("th-bright", "Brightness", None, Some(("Darker", "Lighter")), (0.0, 100.0, 1.0), 50.0, |p| p.brightness, |p, v| p.brightness = v, pct, cx),
            self.toggle_row("th-hl", "Highlight buttons", None, |p| p.highlight, |p, v| p.highlight = v, cx),
        ];
        let glass = vec![
            self.slider_row(
                "nx-blur",
                "Blur",
                Some("Blurs what is behind the cards and the player. Easiest to see with a background image; the album glow is already soft."),
                Some(("Off", "Strong")),
                (0.0, 40.0, 1.0),
                24.0,
                |p| p.noxx_blur,
                |p, v| p.noxx_blur = v,
                |v| format!("{v:.0}px"),
                cx,
            ),
            self.slider_row(
                "nx-glass",
                "Card opacity",
                Some("Lower lets more of the background show through the cards."),
                Some(("See-through", "Solid")),
                (40.0, 100.0, 1.0),
                84.0,
                |p| p.noxx_glass,
                |p, v| p.noxx_glass = v,
                pct,
                cx,
            ),
            self.slider_row(
                "nx-glow",
                "Album glow",
                Some("How bright the colour from the playing cover is behind the app. Turn the glow itself on or off in Banners > Cover background."),
                Some(("Off", "Full")),
                (0.0, 100.0, 1.0),
                60.0,
                |p| p.noxx_glow,
                |p, v| p.noxx_glow = v,
                pct,
                cx,
            ),
            self.slider_row(
                "nx-dim",
                "Darken background",
                Some("Dims the glow or your own image so text stays easy to read. Pick an image in Banners > Background media."),
                Some(("None", "Dark")),
                (0.0, 90.0, 1.0),
                0.0,
                |p| p.noxx_dim,
                |p, v| p.noxx_dim = v,
                pct,
                cx,
            ),
        ];
        let layout = vec![self.seg_row(
            "nx-layout",
            "Layout",
            Some("Minimal: a short side bar with one Library page. Full: every page in the side bar."),
            &[(NoxxLayout::Minimal, "Minimal"), (NoxxLayout::Full, "Full")],
            |p| p.noxx_layout,
            |p, v| p.noxx_layout = v,
            cx,
        )];
        vec![
            self.group("Colours", colour),
            self.group("Background and glass", glass),
            self.group("", layout),
        ]
    }

    /// Pick an image for the banner or the window background.
    fn pick_media(&mut self, banner: bool, cx: &mut Context<Self>) {
        let rx_ = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(if banner { "Use as banner" } else { "Use as background" }.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx_.await else { return };
            let Some(p) = paths.first().map(|p| p.display().to_string()) else { return };
            let _ = this.update(cx, |this, cx| {
                this.set_prefs(cx, |prefs| {
                    if banner {
                        prefs.banner_media = Some(p.clone())
                    } else {
                        prefs.bg_media = Some(p.clone())
                    }
                })
            });
        })
        .detach();
    }

    fn media_row(&mut self, banner: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.state.read(cx).prefs;
        let cur = if banner { p.banner_media.clone() } else { p.bg_media.clone() };
        let key = if banner { "media-banner" } else { "media-bg" };
        let pick = self
            .button(format!("{key}-pick"), Some(IconName::Upload), Some("Choose image".into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_media(banner, cx)));
        let clear = cur.is_some().then(|| {
            self.button(format!("{key}-clear"), Some(IconName::X), None, Kind::OnRaised, 32.0, cx)
                .tooltip(super::widgets::tip("Remove"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_prefs(cx, |p| {
                        if banner {
                            p.banner_media = None
                        } else {
                            p.bg_media = None
                        }
                    })
                }))
        });
        let name = cur
            .as_deref()
            .map(|s| std::path::Path::new(s).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        let control = div().flex().gap(px(6.0)).child(pick).children(clear).into_any_element();
        let title = if banner { "Banner media" } else { "Background media" };
        let desc = name.unwrap_or_else(|| {
            if banner {
                "An image instead of the cover in banners.".into()
            } else {
                "An image behind the whole app.".into()
            }
        });
        self.row(title, Some(&desc), control)
    }

    fn banners_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let banners = vec![
            self.toggle_row("ban-on", "Enable banners", None, |p| p.banners, |p, v| p.banners = v, cx),
            self.toggle_row("ban-track", "Track banners", Some("The playing cover behind the right panel."), |p| p.track_banners, |p, v| p.track_banners = v, cx),
            self.media_row(true, cx),
            self.seg_row("ban-fit", "Banner fit", None, &[(Fit::Fit, "Fit"), (Fit::Zoom, "Zoom"), (Fit::Stretch, "Stretch")], |p| p.banner_fit, |p, v| p.banner_fit = v, cx),
            self.slider_row("ban-blur", "Banner blur", None, None, (0.0, 12.0, 1.0), 3.0, |p| p.banner_blur, |p, v| p.banner_blur = v, |v| format!("{v:.0}px"), cx),
            self.slider_row("ban-op", "Banner opacity", None, None, (20.0, 100.0, 1.0), 100.0, |p| p.banner_opacity, |p, v| p.banner_opacity = v, pct, cx),
            self.slider_row("ban-fade", "Banner fade", None, None, (20.0, 100.0, 1.0), 38.0, |p| p.banner_fade, |p, v| p.banner_fade = v, pct, cx),
        ];
        let bg = vec![
            self.media_row(false, cx),
            self.slider_row("bg-op", "Opacity", None, None, (5.0, 100.0, 1.0), 100.0, |p| p.bg_opacity, |p, v| p.bg_opacity = v, pct, cx),
            self.slider_row("bg-blur", "Blur", None, None, (0.0, 40.0, 1.0), 0.0, |p| p.bg_blur, |p, v| p.bg_blur = v, |v| format!("{v:.0}px"), cx),
            self.toggle_row("cover-bg", "Cover background", Some("The album glow behind the app."), |p| p.cover_bg, |p, v| p.cover_bg = v, cx),
            self.slider_row(
                "cover-bg-k",
                "Cover background brightness",
                None,
                None,
                (5.0, 100.0, 1.0),
                30.0,
                |p| p.cover_bg_brightness,
                |p, v| p.cover_bg_brightness = v,
                pct,
                cx,
            ),
        ];
        vec![self.group("Banners", banners), self.group("Background", bg)]
    }

    fn tracks_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.state.read(cx).prefs.clone();
        let bar = vec![
            self.toggle_row("wavy", "Wavy progress bar", None, |p| p.wavy_progress, |p, v| p.wavy_progress = v, cx),
            self.toggle_row("knob", "Progress bar knob", None, |p| p.progress_knob, |p, v| p.progress_knob = v, cx),
            self.toggle_row("pbg", "Progress bar background", None, |p| p.progress_bg, |p, v| p.progress_bg = v, cx),
            self.slider_row(
                "xfade",
                "Crossfade",
                Some("Fades one song into the next."),
                Some(("Off", "12 s")),
                (0.0, 12.0, 1.0),
                4.0,
                |p| p.crossfade,
                |p, v| p.crossfade = v,
                |v| if v == 0.0 { "Off".into() } else { format!("{v:.0} s") },
                cx,
            ),
        ];
        let lists = vec![
            self.toggle_row("search-artists", "Show artists in search", None, |p| p.search_artists, |p, v| p.search_artists = v, cx),
            self.toggle_row("show-local", "Show My files tab", None, |p| p.show_local, |p, v| p.show_local = v, cx),
            self.toggle_row("smooth-presets", "Smooth preset transitions", None, |p| p.sound.smooth_presets, |p, v| p.sound.smooth_presets = v, cx),
            self.toggle_row("persist-sound", "Save sound settings", Some("Keep the Sound tab's changes after a restart."), |p| p.sound.persist, |p, v| p.sound.persist = v, cx),
        ];
        const LANGS: [(&str, &str); 10] = [
            ("en", "English"),
            ("es", "Spanish"),
            ("fr", "French"),
            ("de", "German"),
            ("it", "Italian"),
            ("pt", "Portuguese"),
            ("ru", "Russian"),
            ("uk", "Ukrainian"),
            ("ja", "Japanese"),
            ("ko", "Korean"),
        ];
        let lang_name = LANGS.iter().find(|l| l.0 == p.lyrics_lang).map(|l| l.1).unwrap_or("English").to_string();
        let lang_dd = self.dropdown(
            "ly-lang",
            lang_name,
            LANGS
                .iter()
                .map(|(k, n)| {
                    let k = k.to_string();
                    (n.to_string(), Cmd::Prefs(Rc::new(move |p: &mut Prefs| p.lyrics_lang = k.clone())))
                })
                .collect(),
            150.0,
            cx,
        );
        const EASES: [(LyricsEase, &str); 7] = [
            (LyricsEase::InOut, "Ease in-out"),
            (LyricsEase::Quad, "Quad"),
            (LyricsEase::Sine, "Sine"),
            (LyricsEase::OutQuart, "Out quart"),
            (LyricsEase::OutSine, "Out sine"),
            (LyricsEase::Expo, "Expo"),
            (LyricsEase::Linear, "Linear"),
        ];
        let ease_name = EASES.iter().find(|e| e.0 == p.lyrics_ease).map(|e| e.1).unwrap_or("Ease in-out").to_string();
        let ease_dd = self.dropdown(
            "ly-ease",
            ease_name,
            EASES
                .iter()
                .map(|(e, n)| {
                    let e = *e;
                    (n.to_string(), Cmd::Prefs(Rc::new(move |p: &mut Prefs| p.lyrics_ease = e)))
                })
                .collect(),
            150.0,
            cx,
        );
        let lyrics = vec![
            self.toggle_row("ly-tr", "Lyrics translation", None, |p| p.lyrics_translate, |p, v| p.lyrics_translate = v, cx),
            self.row("Translation language", None, lang_dd),
            self.toggle_row("ly-auto", "Auto-translate", None, |p| p.lyrics_auto_translate, |p, v| p.lyrics_auto_translate = v, cx),
            self.row("Lyrics animation", None, ease_dd),
            self.slider_row(
                "ly-speed",
                "Lyrics animation speed",
                None,
                None,
                (0.5, 2.5, 0.1),
                1.0,
                |p| p.lyrics_speed,
                |p, v| p.lyrics_speed = v,
                |v| format!("{v:.1}x"),
                cx,
            ),
            self.seg_row(
                "ly-style",
                "Word mode style",
                None,
                &[(WordStyle::Gradient, "Gradient"), (WordStyle::Words, "Words")],
                |p| p.lyrics_word_style,
                |p, v| p.lyrics_word_style = v,
                cx,
            ),
            self.slider_row("ly-tight", "Gradient tightness", None, None, (2.0, 24.0, 1.0), 2.0, |p| p.lyrics_tight, |p, v| p.lyrics_tight = v, pct, cx),
        ];
        let devices = vec![
            self.toggle_row("unplug", "Pause when headphones disconnect", None, |p| p.pause_on_unplug, |p, v| p.pause_on_unplug = v, cx),
            self.toggle_row("awake", "Keep the screen awake while playing", None, |p| p.keep_awake, |p, v| p.keep_awake = v, cx),
        ];
        // Songs you don't want to hear, newest first.
        let mut blocked: Vec<AnyElement> = Vec::new();
        for (i, b) in p.blocked.iter().enumerate().rev().take(50) {
            let label = match b {
                Blocked::Song { title, artist, .. } => format!("{title} · {artist}"),
                Blocked::Artist { name } => format!("{name} (artist)"),
            };
            let allow = self
                .button(format!("allow-{i}"), None, Some("Allow".into()), Kind::OnRaised, 28.0, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_prefs(cx, |p| {
                        if i < p.blocked.len() {
                            p.blocked.remove(i);
                        }
                    })
                }));
            blocked.push(self.row(&label, None, allow.into_any_element()));
        }
        if blocked.is_empty() {
            blocked.push(
                div()
                    .text_size(tx(13.0))
                    .text_color(c(DIM))
                    .child("Nothing blocked. Use “Don't play this song” in a song's menu.")
                    .into_any_element(),
            );
        }
        vec![
            self.group("Progress bar and crossfade", bar),
            self.group("Lists", lists),
            self.group("Lyrics", lyrics),
            self.group("Devices", devices),
            self.group("Songs you don't want to hear", blocked),
        ]
    }

    fn integrations_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let acct = self.state.read(cx).account.clone();
        let sc = if acct.signed_in && acct.expired {
            let again = self
                .button("sc-again", Some(IconName::LogIn), Some("Reconnect".into()), Kind::Accent, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(super::ModalKind::SignIn, w, cx)));
            let out = self
                .button("sc-out", Some(IconName::LogOut), Some("Disconnect".into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::SignOut, w, cx)));
            self.row(
                &format!("SoundCloud · {}", acct.name.clone().unwrap_or_default()),
                Some("Your SoundCloud session expired. Reconnect to sync your likes again."),
                div().flex().gap(px(6.0)).child(again).child(out).into_any_element(),
            )
        } else if acct.signed_in {
            let sync = self
                .button("sc-sync", Some(IconName::RefreshCw), Some("Sync likes".into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.update(cx, |s, cx| s.reload_library(cx));
                    this.info("Likes synced", cx);
                }));
            let out = self
                .button("sc-out", Some(IconName::LogOut), Some("Disconnect".into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::SignOut, w, cx)));
            self.row(
                &format!("SoundCloud · {}", acct.name.clone().unwrap_or_default()),
                Some("Likes sync on launch and every 30 minutes."),
                div().flex().gap(px(6.0)).child(sync).child(out).into_any_element(),
            )
        } else {
            self.button_row(
                "sc-in",
                "SoundCloud",
                Some("Connect to sync your likes and playlists."),
                "Connect",
                |this, w, cx| this.open_modal(super::ModalKind::SignIn, w, cx),
                cx,
            )
        };
        let tools = self.state.read(cx).sys.tools.clone();
        let (tools_desc, tools_btn) = match &tools {
            None => ("Checking…".to_string(), None),
            Some(t) if t.downloading => (format!("Downloading yt-dlp… {}%", t.percent), None),
            Some(t) => match (&t.ytdlp, &t.error) {
                (_, Some(e)) => (format!("Download failed: {e}"), Some("Try again")),
                (Some(path), None) => (format!("Installed · {path}"), Some("Update")),
                (None, None) => ("Needed for some YouTube songs and downloads.".to_string(), Some("Download")),
            },
        };
        let tools_ctl = match tools_btn {
            Some(label) => self
                .button("ytdlp", Some(IconName::Download), Some(label.into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.install_ytdlp(cx))))
                .into_any_element(),
            None => div().into_any_element(),
        };
        let yt = vec![
            self.row("yt-dlp", Some(&tools_desc), tools_ctl),
            self.toggle_row(
                "album-ver",
                "Album version of music videos",
                Some("Play the album recording instead of the video's audio when there is one."),
                |p| p.album_version,
                |p, v| p.album_version = v,
                cx,
            ),
        ];
        let discord = vec![self.toggle_row(
            "discord",
            "Discord status",
            Some("Show what you are listening to on Discord."),
            |p| p.discord_rpc,
            |p, v| p.discord_rpc = v,
            cx,
        )];
        let imports = vec![self.button_row(
            "import",
            "Import playlists",
            Some("From Spotify, YouTube, YouTube Music, SoundCloud or Apple Music."),
            "Import",
            |this, w, cx| this.run(Cmd::ImportPlaylist, w, cx),
            cx,
        )];
        vec![
            self.group("Accounts", vec![sc]),
            self.group("YouTube", yt),
            self.group("Discord", discord),
            self.group("Imports", imports),
        ]
    }

    fn storage_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let st = self.state.read(cx);
        let summary = st
            .library
            .ready()
            .map(|l| {
                format!(
                    "{} liked · {} playlists · {} downloaded · {} files",
                    l.likes.len(),
                    l.local_playlists.len() + l.playlists.len(),
                    l.downloads.iter().filter(|d| d.state == DownloadState::Done).count(),
                    l.local_files.len()
                )
            })
            .unwrap_or_default();
        let limit = st.prefs.cache_limit_gb;
        let folders_now = st.prefs.local_folders.clone();
        let dls = st.prefs.download_folder.clone();
        let cache_desc = match &st.sys.cache {
            Some(ci) => format!(
                "{} songs · {} of {} · other data {}",
                ci.songs,
                crate::prefs_bridge::fmt_bytes(ci.song_bytes),
                crate::prefs_bridge::fmt_bytes(ci.limit_bytes),
                crate::prefs_bridge::fmt_bytes(ci.other_bytes)
            ),
            None => "Counting…".to_string(),
        };
        let lib = vec![self.row("Your library", Some(&summary), div().into_any_element())];
        let sizes: [(f32, &'static str); 6] = [(0.5, "0.5 GB"), (1.0, "1 GB"), (3.0, "3 GB"), (5.0, "5 GB"), (10.0, "10 GB"), (20.0, "20 GB")];
        let size_seg = self.segmented("cache-size", &sizes, limit, |this, v, _, cx| this.set_prefs(cx, |p| p.cache_limit_gb = v), cx);
        let cache = vec![
            self.toggle_row("song-cache", "Song cache", Some("Keeps songs you play so they start instantly next time."), |p| p.song_cache, |p, v| p.song_cache = v, cx),
            self.row("Cache size", None, size_seg.into_any_element()),
            self.button_row(
                "cache-clear",
                "Clear cache",
                Some(&cache_desc),
                "Clear",
                |this, _, cx| this.state.update(cx, |s, cx| s.load_cache_info(true, cx)),
                cx,
            ),
            self.toggle_row("auto-likes", "Liked songs offline", Some("Download songs you like automatically."), |p| p.auto_likes, |p, v| p.auto_likes = v, cx),
            self.slider_row(
                "auto-likes-max",
                "Most liked songs to keep offline",
                None,
                None,
                (50.0, 2000.0, 50.0),
                250.0,
                |p| p.auto_likes_max as f32,
                |p, v| p.auto_likes_max = v as u32,
                |v| format!("{v:.0}"),
                cx,
            ),
        ];
        let mut folders = Vec::new();
        for (i, f) in folders_now.iter().enumerate() {
            let rm = self
                .button(format!("local-rm-{i}"), Some(IconName::X), None, Kind::OnRaised, 32.0, cx)
                .tooltip(super::widgets::tip("Remove from My files"));
            let f2 = f.clone();
            let rm = rm.on_click(cx.listener(move |this, _, _, cx| {
                let f = f2.clone();
                this.set_prefs(cx, |p| {
                    p.local_folders.retain(|x| *x != f);
                    p.music_folder = p.local_folders.first().cloned();
                })
            }));
            folders.push(self.row(f, None, rm.into_any_element()));
        }
        let add = self
            .button("music-folder", Some(IconName::Plus), Some("Add folder".into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.pick_folder(super::library::FolderPref::Music, cx)));
        let rescan = self
            .button("local-rescan", Some(IconName::RefreshCw), Some("Rescan".into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.rescan_local(cx))));
        folders.push(self.row(
            "My files",
            Some(if folders_now.is_empty() { "Add folders with your music to play them in noxx." } else { "Folders noxx plays your own music from." }),
            div().flex().gap(px(6.0)).child(add).children((!folders_now.is_empty()).then_some(rescan)).into_any_element(),
        ));
        let choose = self
            .button("dl-folder-set", None, Some("Choose".into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.pick_folder(super::library::FolderPref::Downloads, cx)));
        let reset = dls.is_some().then(|| {
            self.button("dl-folder-reset", Some(IconName::X), None, Kind::OnRaised, 32.0, cx)
                .tooltip(super::widgets::tip("Back to the default folder"))
                .on_click(cx.listener(|this, _, _, cx| this.set_prefs(cx, |p| p.download_folder = None)))
        });
        folders.push(self.row(
            "Download folder",
            Some(dls.as_deref().unwrap_or("The default Music folder")),
            div().flex().gap(px(6.0)).child(choose).children(reset).into_any_element(),
        ));
        vec![
            self.group("Library", lib),
            self.group("Cache and offline", cache),
            self.group("Folders", folders),
        ]
    }

    fn advanced_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let feed = vec![
            self.toggle_row("albums", "Albums in search", None, |p| p.albums_in_search, |p, v| p.albums_in_search = v, cx),
            self.toggle_row("home-amb", "Ambient light behind My Wave", None, |p| p.home_ambient, |p, v| p.home_ambient = v, cx),
            self.toggle_row("wave", "My Wave recommendations", None, |p| p.my_wave, |p, v| p.my_wave = v, cx),
            self.toggle_row("jump", "Jump back in", None, |p| p.jump_back, |p, v| p.jump_back = v, cx),
            self.toggle_row("reduce", "Reduce motion", None, |p| p.reduce_motion, |p, v| p.reduce_motion = v, cx),
        ];
        let system = vec![
            self.toggle_row("tray", "Minimize to tray on close", None, |p| p.tray_on_close, |p, v| p.tray_on_close = v, cx),
            self.toggle_row("media-keys", "Capture media keys", None, |p| p.media_keys, |p, v| p.media_keys = v, cx),
            self.toggle_row("multi", "Allow multiple instances", None, |p| p.multi_instance, |p, v| p.multi_instance = v, cx),
        ];
        let lyrics = vec![
            self.toggle_row("ly-online", "Find lyrics online (LRCLIB)", None, |p| p.lyrics_online, |p, v| p.lyrics_online = v, cx),
            self.toggle_row("ly-karaoke", "Karaoke sweep", None, |p| p.lyrics_karaoke, |p, v| p.lyrics_karaoke = v, cx),
            self.toggle_row("ly-scroll", "Auto-scroll lyrics", None, |p| p.lyrics_autoscroll, |p, v| p.lyrics_autoscroll = v, cx),
        ];
        let fx = vec![
            self.toggle_row("mesh", "Background mesh gradient", None, |p| p.mesh, |p, v| p.mesh = v, cx),
            self.toggle_row("mesh-follow", "Mesh follows theme intensity", None, |p| p.mesh_follow, |p, v| p.mesh_follow = v, cx),
            self.toggle_row("mesh-cover", "Mesh colour from the current cover", None, |p| p.mesh_cover, |p, v| p.mesh_cover = v, cx),
            self.toggle_row("ui-alpha-auto", "Lower interface opacity for backgrounds", None, |p| p.ui_alpha_auto, |p, v| p.ui_alpha_auto = v, cx),
            self.toggle_row("clip-fx", "Clip effects to panels", None, |p| p.clip_fx, |p, v| p.clip_fx = v, cx),
        ];
        vec![
            self.group("Home and search", feed),
            self.group("System", system),
            self.group("Lyrics", lyrics),
            self.group("Effects", fx),
        ]
    }

    fn about_tab(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let version = env!("CARGO_PKG_VERSION");
        let diag = format!(
            "noxx {version} · {} {} · {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.state.read(cx).prefs.sound.summary()
        );
        let about = vec![
            self.row("noxx", Some(&format!("Version {version}")), div().into_any_element()),
            self.button_row("keys", "Keyboard shortcuts", None, "Open", |this, w, cx| this.run(Cmd::ShowShortcuts, w, cx), cx),
            self.button_row(
                "diag",
                "Copy diagnostics",
                None,
                "Copy",
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(diag.clone()));
                    this.info("Diagnostics copied", cx);
                },
                cx,
            ),
        ];
        let updates = vec![
            self.toggle_row("upd-auto", "Check for updates automatically", None, |p| p.updates_auto, |p, v| p.updates_auto = v, cx),
            {
                let st = self.state.read(cx);
                let desc = if st.sys.checking_update {
                    "Checking…".to_string()
                } else {
                    match &st.sys.update {
                        Some(u) if u.available => format!(
                            "noxx {} is available{}",
                            u.version.clone().unwrap_or_default(),
                            if u.manual { " · get it from the download page" } else { "" }
                        ),
                        Some(u) => format!("You have the latest noxx ({})", u.current),
                        None => String::new(),
                    }
                };
                self.button_row(
                    "upd-now",
                    "Check now",
                    (!desc.is_empty()).then_some(desc.as_str()),
                    "Check",
                    |this, _, cx| this.state.update(cx, |s, cx| s.check_update(cx)),
                    cx,
                )
            },
        ];
        vec![self.group("About", about), self.group("Updates", updates)]
    }

    fn custom_themes_tab(&mut self, _cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.group(
            "Custom themes",
            vec![self.row(
                "Colour themes",
                Some(
                    "The native noxx draws its own interface, so CSS themes and the CSS editor are gone. \
                     Colour-token themes (--md-sys-color-*) will be importable here.",
                ),
                div().into_any_element(),
            )],
        )]
    }
}
