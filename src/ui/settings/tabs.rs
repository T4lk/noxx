//! The controls of the Interface, Theme, Banners, Tracks, Storage, Advanced,
//! About and Custom themes tabs, by catalog row id (`catalog.rs` decides where
//! each row sits and what it says).

use super::catalog::{BgSource, bg_source, set_bg_source};
use super::{Act, Ctl, Ctls, pct};
use crate::ui::widgets::{Kind, tip};
use crate::ui::{Cmd, NoxxApp};
use crate::assets::icon;
use crate::model::*;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::rc::Rc;

fn px_(v: f32) -> String {
    format!("{v:.0}px")
}

impl NoxxApp {
    pub(super) fn interface_ctls(&mut self, cx: &mut Context<Self>) -> Ctls {
        let mut m = Ctls::new();
        m.insert("ui-scale", self.slide("ui-scale", (80.0, 130.0, 5.0), 100.0, Some(("Compact", "Large")), |p| p.ui_scale, |p, v| p.ui_scale = v, pct, true, cx).desc("Makes everything bigger or smaller. Applies when you let go."));
        m.insert("search-pos", self.seg("search-pos", &[(SearchPos::Left, "Left"), (SearchPos::Middle, "Middle"), (SearchPos::Right, "Right")], |p| p.search_pos, |p, v| p.search_pos = v, cx));
        {
            let cur = self.state.read(cx).search_source;
            let choices = Source::SEARCHABLE.iter().map(|s| (s.label().to_string(), Cmd::SetSource(*s))).collect();
            m.insert("search-engine", Ctl::right(self.dropdown("search-engine", cur.label().to_string(), choices, 170.0, cx)));
        }
        m.insert("no-hand", self.sw("no-hand", |p| p.no_hand_cursor, |p, v| p.no_hand_cursor = v, cx));
        m.insert("autoplay", self.sw("autoplay", |p| p.autoplay, |p, v| p.autoplay = v, cx));
        m.insert("search-hist", self.sw("search-hist", |p| p.search_history, |p, v| p.search_history = v, cx));
        m.insert("resume", self.sw("resume", |p| p.resume_session, |p, v| p.resume_session = v, cx));
        m.insert("docked", self.sw("docked", |p| p.docked_shell, |p, v| p.docked_shell = v, cx));
        m.insert("rail", self.seg("rail", &[(RailMode::Icons, "Icons only"), (RailMode::Normal, "Icons and labels"), (RailMode::Wide, "Your Library")], |p| p.rail, |p, v| p.rail = v, cx));
        m.insert("m3-cover", self.sw("m3-cover", |p| p.m3_cover, |p, v| p.m3_cover = v, cx));
        m.insert("cover-morph", self.sw("cover-morph", |p| p.cover_morph, |p, v| p.cover_morph = v, cx));
        {
            let mut shapes: Vec<(Option<u8>, &'static str)> = vec![(None, "The current one")];
            shapes.extend(crate::ui::shapes::NAMES.iter().enumerate().map(|(i, n)| (Some(i as u8), *n)));
            m.insert("cover-shape", self.pick("cover-shape", &shapes, |p| p.cover_shape, |p, v| p.cover_shape = v, 170.0, cx));
        }
        m.insert(
            "sources",
            self.pick(
                "sources",
                &[(MusicSources::Both, "SoundCloud + YouTube"), (MusicSources::SoundCloud, "SoundCloud only"), (MusicSources::YouTube, "YouTube only")],
                |p| p.music_sources,
                |p, v| p.music_sources = v,
                190.0,
                cx,
            ),
        );
        m.insert("tvk-viz", self.sw("tvk-viz", |p| p.tvk_viz, |p, v| p.tvk_viz = v, cx));
        m.insert("tvk-viz-ly", self.sw("tvk-viz-ly", |p| p.tvk_viz_lyrics, |p, v| p.tvk_viz_lyrics = v, cx));
        m.insert("bar-wave", self.sw("bar-wave", |p| p.bar_wave, |p, v| p.bar_wave = v, cx));
        m.insert("viz-op", self.slide("viz-op", (10.0, 100.0, 5.0), 85.0, Some(("10%", "100%")), |p| p.viz_opacity, |p, v| p.viz_opacity = v, pct, false, cx));
        m.insert("viz-smooth", self.slide("viz-smooth", (0.0, 95.0, 1.0), 70.0, Some(("Snappy", "Calm")), |p| p.viz_smooth, |p, v| p.viz_smooth = v, pct, false, cx));
        m.insert("viz-sens", self.slide("viz-sens", (30.0, 300.0, 5.0), 100.0, Some(("Low", "High")), |p| p.viz_sens, |p, v| p.viz_sens = v, pct, false, cx));
        m.insert("np-glow", self.sw("np-glow", |p| p.np_glow, |p, v| p.np_glow = v, cx));
        m.insert("np-glow-k", self.slide("np-glow-k", (0.0, 100.0, 5.0), 60.0, None, |p| p.np_glow_intensity, |p, v| p.np_glow_intensity = v, pct, false, cx));
        m.insert("mini-pos", self.seg("mini-pos", &[(MiniPos::TopLeft, "Top left"), (MiniPos::TopCenter, "Top centre"), (MiniPos::TopRight, "Top right")], |p| p.mini_pos, |p, v| p.mini_pos = v, cx));
        m.insert("mini-cover", self.seg("mini-cover", &MiniCover::ALL, |p| p.mini_cover, |p, v| (p.mini_cover, p.mini_cover_picked) = (v, true), cx));
        m.insert(
            "mini-viz",
            self.seg("mini-viz", &[(MiniViz::Bars, "Bars"), (MiniViz::Wave, "Wave"), (MiniViz::Dots, "Dots"), (MiniViz::Off, "Off")], |p| p.mini_viz, |p, v| p.mini_viz = v, cx),
        );
        m.insert("mini-min", self.sw("mini-min", |p| p.mini_on_minimize, |p, v| p.mini_on_minimize = v, cx));
        {
            let open = crate::ui::mini::is_open(cx);
            m.insert("mini-open", self.btn("mini-open", if open { "Close" } else { "Open" }, |this, _, cx| crate::ui::mini::toggle(&this.state, cx), cx));
        }
        m.insert("font-scale", self.slide("font-scale", (80.0, 130.0, 5.0), 100.0, Some(("Small", "Large")), |p| p.font_scale, |p, v| p.font_scale = v, pct, true, cx));
        m.insert("radius", self.slide("radius", (0.0, 32.0, 4.0), 16.0, Some(("Sharp", "Round")), |p| p.radius, |p, v| p.radius = v, px_, false, cx));
        m.insert("ui-alpha", self.slide("ui-alpha", (20.0, 100.0, 1.0), 100.0, Some(("20%", "100%")), |p| p.ui_alpha, |p, v| p.ui_alpha = v, pct, false, cx));
        m.insert("text-alpha", self.slide("text-alpha", (1.0, 100.0, 1.0), 100.0, Some(("1%", "100%")), |p| p.text_alpha, |p, v| p.text_alpha = v, pct, false, cx));
        m.insert("np-cover", self.seg("np-cover", &[(NpCover::Large, "Large"), (NpCover::Shaped, "Shaped")], |p| p.np_cover, |p, v| p.np_cover = v, cx));
        m.insert("np-tint", self.sw("np-tint", |p| p.np_tint, |p, v| p.np_tint = v, cx));
        m.insert("np-next", self.sw("np-next", |p| p.np_show_next, |p, v| p.np_show_next = v, cx));
        m.insert("np-artist", self.sw("np-artist", |p| p.np_show_artist, |p, v| p.np_show_artist = v, cx));
        m.insert("np-credits", self.sw("np-credits", |p| p.np_show_credits, |p, v| p.np_show_credits = v, cx));
        m.insert(
            "motion-speed",
            self.seg(
                "motion-speed",
                &[(Speed(50), "0.5×"), (Speed(100), "1×"), (Speed(150), "1.5×"), (Speed(200), "2×"), (Speed(300), "3×")],
                |p| Speed((p.motion_speed * 100.0).round() as u32),
                |p, v| p.motion_speed = v.0 as f32 / 100.0,
                cx,
            ),
        );
        m.insert("shapes-move", self.sw("shapes-move", |p| p.shapes_move, |p, v| p.shapes_move = v, cx));
        m.insert("perf", self.sw("perf", |p| p.perf_mode, |p, v| p.perf_mode = v, cx));
        m.insert(
            "frame-rate",
            self.seg(
                "frame-rate",
                &[(FrameRate::Fps30, "30"), (FrameRate::Fps60, "60"), (FrameRate::Fps120, "120"), (FrameRate::Display, "Match display")],
                |p| p.frame_rate,
                |p, v| p.frame_rate = v,
                cx,
            ),
        );
        m
    }

    pub(super) fn theme_ctls(&mut self, cx: &mut Context<Self>) -> Ctls {
        let p = self.state.read(cx).prefs.clone();
        let mut m = Ctls::new();
        {
            // One choice for what is behind the app (the switcher's Appearance
            // › Background); only that source's sliders show under it.
            let cur = bg_source(&p);
            let seg = self.segmented(
                "bg-source",
                &[(BgSource::None, "None"), (BgSource::Glow, "Album glow"), (BgSource::Mesh, "Mesh"), (BgSource::Image, "Picture")],
                cur,
                |this, s, _, cx| {
                    let last = this.state.read(cx).prefs.bg_media_last.clone();
                    if s == BgSource::Image && last.is_none() {
                        this.pick_media(false, cx);
                    } else {
                        this.set_prefs(cx, |p| set_bg_source(p, s, last));
                    }
                },
                cx,
            );
            m.insert("bg-source", Ctl::under(seg));
        }
        {
            // W5's mesh controls (glow.rs `mesh_rows`), shown with the Mesh source.
            let rows = self.mesh_rows(cx);
            m.insert("mesh-config", Ctl::under(div().flex().flex_col().children(rows)));
        }
        m.insert("nx-blur", self.slide("nx-blur", (0.0, 40.0, 1.0), 24.0, Some(("Off", "Strong")), |p| p.noxx_blur, |p, v| p.noxx_blur = v, px_, false, cx));
        m.insert("nx-glass", self.slide("nx-glass", (40.0, 100.0, 1.0), 84.0, Some(("See-through", "Solid")), |p| p.noxx_glass, |p, v| p.noxx_glass = v, pct, false, cx));
        m.insert("nx-glow", self.slide("nx-glow", (0.0, 100.0, 1.0), 60.0, Some(("Off", "Full")), |p| p.noxx_glow, |p, v| p.noxx_glow = v, pct, false, cx));
        m.insert("nx-dim", self.slide("nx-dim", (0.0, 90.0, 1.0), 0.0, Some(("None", "Dark")), |p| p.noxx_dim, |p, v| p.noxx_dim = v, pct, false, cx));
        m.insert("nx-layout", self.seg("nx-layout", &[(NoxxLayout::Minimal, "Minimal"), (NoxxLayout::Full, "Full")], |p| p.noxx_layout, |p, v| p.noxx_layout = v, cx));
        m.insert(
            "th-mode",
            self.seg("th-mode", &[(ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark"), (ThemeMode::Auto, "Auto (album)")], |p| p.theme_mode, |p, v| p.theme_mode = v, cx),
        );
        {
            // Palette styles as preview cards: each a little window in that
            // style's colours for the current accent (shown with some colour
            // even while Colour intensity is at black and white).
            let light = p.theme_mode == ThemeMode::Light;
            let mut cards = div().flex().flex_wrap().gap(px(10.0));
            for (key, label, ..) in crate::palette::STYLES {
                let on = p.palette_style == key;
                let pal = crate::palette::palette(p.accent, light, p.intensity.max(60.0), p.brightness, key);
                let raw = |hex: u32| Hsla::from(rgb(hex));
                let dot = |hex: u32, s: f32| div().size(px(s)).flex_none().rounded_full().bg(raw(hex));
                let k = format!("th-style-{key}");
                let preview = div()
                    .h(px(70.0))
                    .rounded(rx(14.0))
                    .bg(raw(pal.bg))
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .rounded(rx(10.0))
                            .bg(raw(pal.container_high))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(dot(pal.primary, 18.0))
                            .child(dot(pal.secondary, 12.0))
                            .child(dot(pal.tertiary, 12.0)),
                    )
                    .child(div().h(px(8.0)).w(relative(0.6)).rounded(rx(4.0)).bg(raw(pal.primary_container)));
                cards = cards.child(
                    self.surface(k, if on { c(HIGHEST) } else { c(HOVER) }, c(HIGHEST), c(BRIGHT), 20.0, cx)
                        .w(px(138.0))
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .when(on, |d| {
                            d.shadow(vec![BoxShadow {
                                color: c(ACCENT),
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(2.0),
                                inset: true,
                            }])
                        })
                        .child(preview)
                        .child(
                            div()
                                .px(px(4.0))
                                .pb(px(2.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(tx(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if on { c(TEXT) } else { c(DIM) })
                                .child(label)
                                .children(on.then(|| icon(IconName::CircleCheck, 15.0, c(ACCENT)))),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.set_prefs(cx, |p| p.palette_style = key.to_string()))),
                );
            }
            let cur = crate::palette::STYLES.iter().find(|s| s.0 == p.palette_style).map(|s| s.1).unwrap_or("Classic");
            m.insert("th-style", Ctl::under(cards).value(cur));
        }
        {
            let mut sw = div().flex().flex_wrap().gap(px(12.0));
            let mut cur_name = String::from("Custom");
            for (name, hex) in crate::palette::SWATCHES {
                let on = p.accent == hex;
                if on {
                    cur_name = name.to_string();
                }
                sw = sw.child(
                    div()
                        .id(SharedString::from(format!("sw-{name}")))
                        .size(px(40.0))
                        .rounded_full()
                        .bg(c(hex))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(on, |d| {
                            d.shadow(vec![
                                BoxShadow {
                                    color: c(RAISED),
                                    offset: point(px(0.0), px(0.0)),
                                    blur_radius: px(0.0),
                                    spread_radius: px(3.0),
                                    inset: false,
                                },
                                BoxShadow {
                                    color: c(hex),
                                    offset: point(px(0.0), px(0.0)),
                                    blur_radius: px(0.0),
                                    spread_radius: px(5.0),
                                    inset: false,
                                },
                            ])
                            .child(icon(IconName::Check, 18.0, Hsla::from(rgb(0x111114))))
                        })
                        .tooltip(tip(name))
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
            m.insert("th-accent", Ctl::under(sw).value(cur_name));
        }
        {
            let hue = crate::palette::hex_to_hsl(p.accent).0;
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
            m.insert("th-hue", Ctl::under(s).value(format!("{hue:.0}°")));
        }
        m.insert("th-int", self.slide("th-int", (0.0, 100.0, 1.0), 0.0, Some(("Black & white", "Vivid")), |p| p.intensity, |p, v| p.intensity = v, pct, false, cx));
        m.insert("th-bright", self.slide("th-bright", (0.0, 100.0, 1.0), 50.0, Some(("Dark", "Bright")), |p| p.brightness, |p, v| p.brightness = v, pct, false, cx));
        m.insert("th-hl", self.sw("th-hl", |p| p.highlight, |p, v| p.highlight = v, cx));
        m
    }

    /// Pick an image for the banner or the window background.
    pub(super) fn pick_media(&mut self, banner: bool, cx: &mut Context<Self>) {
        let rx_ = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(if banner { "Use as banner" } else { "Use as background" }.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx_.await else { return };
            let Some(first) = paths.into_iter().next() else { return };
            #[cfg(target_os = "android")]
            let first = match cx.background_executor().spawn(async move { keep_picked(&first, banner) }).await {
                Some(kept) => kept,
                None => return,
            };
            let p = first.display().to_string();
            let _ = this.update(cx, |this, cx| {
                this.set_prefs(cx, |prefs| {
                    if banner {
                        prefs.banner_media = Some(p.clone())
                    } else {
                        set_bg_source(prefs, BgSource::Image, Some(p.clone()))
                    }
                })
            });
        })
        .detach();
    }

    fn media_ctl(&mut self, banner: bool, cx: &mut Context<Self>) -> Ctl {
        let p = &self.state.read(cx).prefs;
        let cur = if banner { p.banner_media.clone() } else { p.bg_media.clone() };
        let key = if banner { "media-banner" } else { "media-bg" };
        let pick = self
            .button(format!("{key}-pick"), Some(IconName::Upload), Some(if banner { "Choose image" } else { "Choose another" }.into()), Kind::OnRaised, 36.0, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_media(banner, cx)));
        let clear = cur.is_some().then(|| {
            self.button(format!("{key}-clear"), None, Some(if banner { "Reset to track art" } else { "Remove" }.into()), Kind::OnRaised, 36.0, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_prefs(cx, |p| {
                        if banner {
                            p.banner_media = None
                        } else {
                            set_bg_source(p, BgSource::None, None);
                            p.bg_media_last = None;
                        }
                    })
                }))
        });
        let name = cur.as_deref().map(|s| std::path::Path::new(s).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        let ctl = Ctl::right(div().flex().gap(px(6.0)).child(pick).children(clear));
        match name {
            Some(n) => ctl.desc(n),
            None => ctl,
        }
    }

    pub(super) fn banners_ctls(&mut self, cx: &mut Context<Self>) -> Ctls {
        let mut m = Ctls::new();
        m.insert("ban-on", self.sw("ban-on", |p| p.banners, |p, v| p.banners = v, cx));
        m.insert("ban-track", self.sw("ban-track", |p| p.track_banners, |p, v| p.track_banners = v, cx));
        m.insert("ban-media", self.media_ctl(true, cx));
        m.insert("ban-fit", self.seg("ban-fit", &[(Fit::Fit, "Fit"), (Fit::Zoom, "Zoom"), (Fit::Stretch, "Stretch")], |p| p.banner_fit, |p, v| p.banner_fit = v, cx));
        m.insert("ban-blur", self.slide("ban-blur", (0.0, 12.0, 1.0), 3.0, Some(("0px", "12px")), |p| p.banner_blur, |p, v| p.banner_blur = v, px_, false, cx));
        m.insert("ban-op", self.slide("ban-op", (20.0, 100.0, 5.0), 100.0, Some(("20%", "100%")), |p| p.banner_opacity, |p, v| p.banner_opacity = v, pct, false, cx));
        m.insert("ban-fade", self.slide("ban-fade", (20.0, 100.0, 2.0), 38.0, Some(("Top", "Deep")), |p| p.banner_fade, |p, v| p.banner_fade = v, pct, false, cx));
        m.insert("bg-media", self.media_ctl(false, cx));
        m.insert("bg-op", self.slide("bg-op", (5.0, 100.0, 5.0), 100.0, Some(("5%", "100%")), |p| p.bg_opacity, |p, v| p.bg_opacity = v, pct, false, cx));
        m.insert("bg-blur", self.slide("bg-blur", (0.0, 40.0, 1.0), 0.0, Some(("0px", "40px")), |p| p.bg_blur, |p, v| p.bg_blur = v, px_, false, cx));
        m.insert(
            "cover-bg-k",
            self.slide("cover-bg-k", (5.0, 100.0, 5.0), 30.0, Some(("5%", "100%")), |p| p.cover_bg_brightness, |p, v| p.cover_bg_brightness = v, pct, false, cx),
        );
        m
    }

    pub(super) fn tracks_ctls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Ctls {
        let p = self.state.read(cx).prefs.clone();
        let mut m = Ctls::new();
        m.insert("search-artists", self.sw("search-artists", |p| p.search_artists, |p, v| p.search_artists = v, cx));
        m.insert("show-local", self.sw("show-local", |p| p.show_local, |p, v| p.show_local = v, cx));
        m.insert("smooth-presets", self.sw("smooth-presets", |p| p.sound.smooth_presets, |p, v| p.sound.smooth_presets = v, cx));
        m.insert("persist-sound", self.sw("persist-sound", |p| p.sound.persist, |p, v| p.sound.persist = v, cx));
        m.insert("wavy", self.sw("wavy", |p| p.wavy_progress, |p, v| p.wavy_progress = v, cx));
        m.insert("knob", self.sw("knob", |p| p.progress_knob, |p, v| p.progress_knob = v, cx));
        m.insert("pbg", self.sw("pbg", |p| p.progress_bg, |p, v| p.progress_bg = v, cx));
        m.insert(
            "xfade",
            self.slide("xfade", (0.0, 12.0, 1.0), 4.0, Some(("Off", "12s")), |p| p.crossfade, |p, v| p.crossfade = v, |v| if v == 0.0 { "Off".into() } else { format!("{v:.0}s") }, false, cx),
        );
        // Songs you don't want to hear, newest first.
        {
            let mut list = div().flex().flex_col().gap(px(2.0));
            for (i, b) in p.blocked.iter().enumerate().rev().take(50) {
                let label = match b {
                    Blocked::Song { title, artist, .. } => format!("{title} · {artist}"),
                    Blocked::Artist { name } => format!("{name} (artist)"),
                };
                let allow = self.button(format!("allow-{i}"), None, Some("Allow".into()), Kind::OnRaised, 28.0, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.set_prefs(cx, |p| {
                        if i < p.blocked.len() {
                            p.blocked.remove(i);
                        }
                    })
                }));
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .py(px(3.0))
                        .child(div().min_w_0().truncate().text_size(tx(13.0)).text_color(c(TEXT)).child(label))
                        .child(allow),
                );
            }
            let n = p.blocked.len();
            let def = super::def("blocked").map(|d| d.desc).unwrap_or("");
            let ctl = if n == 0 {
                // A phone has no right-click: the song's menu button opens the same menu.
                let compact = crate::ui::frame_layout().compact;
                let how = if compact { "Open a song's menu" } else { "Right-click a song" };
                Ctl::text().extra(div().text_size(tx(13.0)).text_color(c(MUTE_TEXT)).child(format!("Nothing yet. {how} and pick “Don't play this song”.")))
            } else {
                Ctl::text().desc(format!("{n} blocked. {def}")).extra(list)
            };
            m.insert("blocked", ctl);
        }
        m.insert("ly-tr", self.sw("ly-tr", |p| p.lyrics_translate, |p, v| p.lyrics_translate = v, cx));
        m.insert("ly-lang", self.lang_ctl(&p.lyrics_lang, window, cx));
        m.insert("ly-auto", self.sw("ly-auto", |p| p.lyrics_auto_translate, |p, v| p.lyrics_auto_translate = v, cx));
        const EASES: [(LyricsEase, &str); 7] = [
            (LyricsEase::InOut, "Ease in-out (Cubic)"),
            (LyricsEase::Quad, "Smooth (Quad)"),
            (LyricsEase::Sine, "Gentle (Sine)"),
            (LyricsEase::OutQuart, "Ease out (Quart)"),
            (LyricsEase::OutSine, "Soft ease out"),
            (LyricsEase::Expo, "Snappy (Expo)"),
            (LyricsEase::Linear, "Linear"),
        ];
        m.insert("ly-ease", self.pick("ly-ease", &EASES, |p| p.lyrics_ease, |p, v| p.lyrics_ease = v, 190.0, cx));
        m.insert(
            "ly-speed",
            self.slide("ly-speed", (0.5, 2.5, 0.1), 1.0, Some(("0.5x (Slow)", "2.5x (Fast)")), |p| p.lyrics_speed, |p, v| p.lyrics_speed = v, |v| format!("{v:.1}x"), false, cx),
        );
        m.insert("ly-style", self.seg("ly-style", &[(WordStyle::Gradient, "Gradient"), (WordStyle::Words, "Words")], |p| p.lyrics_word_style, |p, v| p.lyrics_word_style = v, cx));
        m.insert("ly-tight", self.slide("ly-tight", (2.0, 24.0, 2.0), 2.0, Some(("2% (Sharp)", "24% (Soft)")), |p| p.lyrics_tight, |p, v| p.lyrics_tight = v, pct, false, cx));
        m.insert("unplug", self.sw("unplug", |p| p.pause_on_unplug, |p, v| p.pause_on_unplug = v, cx));
        m.insert("awake", self.sw("awake", |p| p.keep_awake, |p, v| p.keep_awake = v, cx));
        m
    }

    /// The translation language: a dropdown that opens a searchable list under
    /// the row (Tauri's searchable `dd`, 130 languages).
    fn lang_ctl(&mut self, cur: &str, window: &mut Window, cx: &mut Context<Self>) -> Ctl {
        let langs = super::catalog::LANGS;
        let name = langs.iter().find(|l| l.0 == cur).map(|l| format!("{} ({})", l.1, l.0)).unwrap_or_else(|| cur.to_string());
        let open = self.settings_ui.lang_open;
        let hovered = self.is_hover("ly-lang");
        let button = self
            .surface("ly-lang", c(HIGHEST), c(BRIGHT), c(BRIGHTER), 18.0, cx)
            .h(px(36.0))
            .min_w(px(200.0))
            .pl(px(16.0))
            .pr(px(12.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .cursor_pointer()
            .child(div().text_size(tx(13.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).truncate().child(name))
            .child(icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 13.0, if hovered { c(TEXT) } else { c(DIM) }))
            .on_click(cx.listener(|this, _, w, cx| {
                this.settings_ui.lang_open = !this.settings_ui.lang_open;
                if this.settings_ui.lang_open {
                    if let Some(s) = this.settings_ui.lang_search.clone() {
                        let h = s.read(cx).focus_handle(cx);
                        w.focus(&h, cx);
                    }
                }
                cx.notify();
            }));
        let mut ctl = Ctl::right(button);
        if !open {
            return ctl;
        }
        if self.settings_ui.lang_search.is_none() {
            let s = cx.new(|cx| InputState::new(window, cx).placeholder("Search languages"));
            let sub = cx.subscribe_in(&s, window, |this: &mut Self, s, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.settings_ui.lang_query = s.read(cx).value().to_string();
                    cx.notify();
                }
            });
            self.settings_ui.subs.push(sub);
            self.settings_ui.lang_search = Some(s);
        }
        let input = self.settings_ui.lang_search.clone().expect("made above");
        let q = self.settings_ui.lang_query.trim().to_lowercase();
        let mut list = div().id("ly-lang-list").max_h(px(240.0)).overflow_y_scroll().restrict_scroll_to_axis().flex().flex_col().gap(px(1.0));
        let mut any = false;
        for (code, lang) in langs.iter().copied() {
            if !q.is_empty() && !lang.to_lowercase().contains(&q) && !code.to_lowercase().starts_with(&q) {
                continue;
            }
            any = true;
            let on = code == cur;
            let key = format!("lang-{code}");
            let hovered = self.is_hover(&key);
            list = list.child(
                self.surface(key, c(PANEL).opacity(0.0), c(HOVER), c(HIGHEST), 16.0, cx)
                    .h(px(32.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .child(div().w(px(16.0)).flex_none().children(on.then(|| icon(IconName::Check, 14.0, c(ACCENT)))))
                    .child(div().flex_1().text_size(tx(13.0)).text_color(if on || hovered { c(TEXT) } else { c(DIM) }).child(lang))
                    .child(div().text_size(tx(11.5)).text_color(c(MUTE_TEXT)).child(code))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_ui.lang_open = false;
                        this.set_prefs(cx, |p| p.lyrics_lang = code.to_string());
                    })),
            );
        }
        if !any {
            list = list.child(div().py(px(8.0)).px(px(10.0)).text_size(tx(12.5)).text_color(c(DIM)).child("No language matches."));
        }
        let field = div()
            .key_context("NoxxInput")
            .h(px(36.0))
            .px(px(14.0))
            .rounded(rx(18.0))
            .bg(c(HOVER))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(icon(IconName::Search, 14.0, c(MUTE)))
            .child(div().flex_1().min_w_0().text_size(tx(13.0)).child(Input::new(&input).appearance(false)));
        ctl = ctl.extra(div().flex().flex_col().gap(px(6.0)).p(px(8.0)).rounded(rx(20.0)).bg(c(HIGHEST).opacity(0.5)).child(field).child(list));
        ctl
    }

    pub(super) fn storage_ctls(&mut self, cx: &mut Context<Self>) -> Ctls {
        let st = self.state.read(cx);
        let (summary, offline) = st
            .library
            .ready()
            .map(|l| {
                let liked = l.likes.len();
                let lists = l.local_playlists.len() + l.playlists.len();
                let done = l.downloads.iter().filter(|d| d.state == DownloadState::Done).count();
                (
                    format!("{liked} liked {} · {lists} {}", if liked == 1 { "song" } else { "songs" }, if lists == 1 { "playlist" } else { "playlists" }),
                    format!("{done} downloaded {}", if done == 1 { "song" } else { "songs" }),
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
        let mut m = Ctls::new();
        m.insert("library", Ctl::text().desc(format!("{summary}. Songs you heart here stay, even if they aren't liked on SoundCloud.")));
        m.insert("auto-likes", self.sw("auto-likes", |p| p.auto_likes, |p, v| p.auto_likes = v, cx));
        m.insert(
            "auto-likes-max",
            self.pick("auto-likes-max", &[(100u32, "Newest 100"), (250, "Newest 250"), (500, "Newest 500"), (0, "All liked songs")], |p| p.auto_likes_max, |p, v| p.auto_likes_max = v, 170.0, cx),
        );
        m.insert("song-cache", self.sw("song-cache", |p| p.song_cache, |p, v| p.song_cache = v, cx));
        {
            const SIZES: [(f32, &str); 6] = [(0.5, "500 MB"), (1.0, "1 GB"), (3.0, "3 GB"), (5.0, "5 GB"), (10.0, "10 GB"), (20.0, "20 GB")];
            let near = SIZES.iter().min_by(|a, b| (a.0 - limit).abs().total_cmp(&(b.0 - limit).abs())).map(|s| s.1).unwrap_or("3 GB").to_string();
            let choices = SIZES.iter().map(|(v, l)| {
                let v = *v;
                (l.to_string(), Cmd::Prefs(Rc::new(move |p: &mut Prefs| p.cache_limit_gb = v)))
            });
            m.insert("cache-size", Ctl::right(self.dropdown("cache-size", near, choices.collect(), 130.0, cx)));
        }
        m.insert("cached", self.btn("cache-clear", "Clear", |this, _, cx| this.state.update(cx, |s, cx| s.load_cache_info(true, cx)), cx).desc(cache_desc));
        m.insert("tools", self.ytdlp_ctl("tools-ytdlp", cx));
        m.insert("offline", Ctl::text().desc(offline));
        // Music folders: one line each, removable; Add and Rescan on the row.
        {
            let mut list = div().flex().flex_col().gap(px(2.0));
            for (i, f) in folders_now.iter().enumerate() {
                let f2 = f.clone();
                let rm = self
                    .button(format!("local-rm-{i}"), Some(IconName::X), None, Kind::OnRaised, 28.0, cx)
                    .tooltip(tip("Remove from My files"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let f = f2.clone();
                        this.set_prefs(cx, |p| {
                            p.local_folders.retain(|x| *x != f);
                            p.music_folder = p.local_folders.first().cloned();
                        })
                    }));
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .py(px(3.0))
                        .child(div().min_w_0().truncate().text_size(tx(13.0)).text_color(c(TEXT)).child(f.clone()))
                        .child(rm),
                );
            }
            let add = self
                .button("music-folder", Some(IconName::Plus), Some("Add".into()), Kind::OnRaised, 36.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(crate::ui::library::FolderPref::Music, cx)));
            let rescan = self
                .button("local-rescan", Some(IconName::RefreshCw), Some("Rescan".into()), Kind::OnRaised, 36.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.rescan_local(cx))));
            let desc = match folders_now.len() {
                0 => "No folders yet. Add folders with your music to play them in noxx.".to_string(),
                1 => folders_now[0].clone(),
                n => format!("{} + {} more", folders_now[0], n - 1),
            };
            let mut ctl = Ctl::right(div().flex().gap(px(6.0)).child(add).children((!folders_now.is_empty()).then_some(rescan))).desc(desc);
            if folders_now.len() > 1 {
                ctl = ctl.extra(list);
            }
            m.insert("music", ctl);
        }
        {
            let choose = self
                .button("dl-folder-set", None, Some("Change".into()), Kind::OnRaised, 36.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(crate::ui::library::FolderPref::Downloads, cx)));
            let reset = dls.is_some().then(|| {
                self.button("dl-folder-reset", None, Some("Reset".into()), Kind::OnRaised, 36.0, cx)
                    .tooltip(tip("Back to the default folder"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_prefs(cx, |p| p.download_folder = None)))
            });
            m.insert(
                "dl-folder",
                Ctl::right(div().flex().gap(px(6.0)).children(reset).child(choose)).desc(dls.unwrap_or_else(|| "The default Music folder".into())),
            );
        }
        m.insert(
            "logs",
            self.btn(
                "logs",
                if cfg!(target_os = "android") { "Share log" } else { "Open folder" },
                |this, _, cx| match crate::crashlog::logs_dir() {
                    // An app's own folder can't be opened on Android.
                    Some(_) if cfg!(target_os = "android") => this.share_log(cx),
                    Some(d) => {
                        let _ = std::fs::create_dir_all(&d);
                        if let Err(e) = crate::system::dialogs::open_path(&d) {
                            log::warn!("open logs folder: {e}");
                            this.info("Couldn't open the logs folder", cx);
                        }
                    }
                    None => this.info("noxx has no data folder", cx),
                },
                cx,
            ),
        );
        m
    }

    /// Android: offers the end of noxx's log to the other apps, without anything private.
    fn share_log(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // Android refuses to pass on more than about 1 MB.
            let read = || crate::system::paths::data_dir().map(|d| noxx_core::logging::shareable(&d, 800, 200_000)).unwrap_or_default();
            let text = cx.background_executor().spawn(async move { read() }).await;
            let _ = this.update(cx, |this, cx| {
                if text.is_empty() {
                    return this.info("The log is empty", cx);
                }
                if let Some(Err(e)) = crate::system::share::text(&text) {
                    log::warn!("share log: {e}");
                    this.info("Couldn't share the log", cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn advanced_ctls(&mut self, cx: &mut Context<Self>) -> Ctls {
        let mut m = Ctls::new();
        m.insert("ly-online", self.sw("ly-online", |p| p.lyrics_online, |p, v| p.lyrics_online = v, cx));
        m.insert("ly-karaoke", self.sw("ly-karaoke", |p| p.lyrics_karaoke, |p, v| p.lyrics_karaoke = v, cx));
        m.insert("ly-scroll", self.sw("ly-scroll", |p| p.lyrics_autoscroll, |p, v| p.lyrics_autoscroll = v, cx));
        m.insert("tray", self.sw("tray", |p| p.tray_on_close, |p, v| p.tray_on_close = v, cx));
        m.insert("autostart", self.sw("autostart", |p| p.start_with_windows, |p, v| p.start_with_windows = v, cx));
        m.insert("autostart-tray", self.sw("autostart-tray", |p| p.start_in_tray, |p, v| p.start_in_tray = v, cx));
        m.insert("media-keys", self.sw("media-keys", |p| p.media_keys, |p, v| p.media_keys = v, cx));
        m.insert("multi", self.sw("multi", |p| p.multi_instance, |p, v| p.multi_instance = v, cx));
        m.insert("mesh", self.sw("mesh", |p| p.mesh, |p, v| p.mesh = v, cx));
        m.insert("mesh-follow", self.sw("mesh-follow", |p| p.mesh_follow, |p, v| p.mesh_follow = v, cx));
        m.insert("mesh-cover", self.sw("mesh-cover", |p| p.mesh_cover, |p, v| p.mesh_cover = v, cx));
        m.insert("ui-alpha-auto", self.sw("ui-alpha-auto", |p| p.ui_alpha_auto, |p, v| p.ui_alpha_auto = v, cx));
        m.insert("clip-fx", self.sw("clip-fx", |p| p.clip_fx, |p, v| p.clip_fx = v, cx));
        m.insert("albums", self.sw("albums", |p| p.albums_in_search, |p, v| p.albums_in_search = v, cx));
        m.insert("home-amb", self.sw("home-amb", |p| p.home_ambient, |p, v| p.home_ambient = v, cx));
        m.insert("wave", self.sw("wave", |p| p.my_wave, |p, v| p.my_wave = v, cx));
        m.insert("jump", self.sw("jump", |p| p.jump_back, |p, v| p.jump_back = v, cx));
        m.insert("reduce", self.sw("reduce", |p| p.reduce_motion, |p, v| p.reduce_motion = v, cx));
        m
    }

    pub(super) fn about_ctls(&mut self, cx: &mut Context<Self>) -> Ctls {
        let version = crate::VERSION;
        let diag = format!("noxx {version} · {} {} · {}", std::env::consts::OS, std::env::consts::ARCH, self.state.read(cx).prefs.sound.summary());
        let mut m = Ctls::new();
        m.insert("app", Ctl::text().desc(format!("Music player · version {version}")).lead(crate::assets::mark(22.0, c(TEXT)).flex_none()));
        m.insert("keys", self.btn("keys", "Keyboard shortcuts", |this, w, cx| this.run(Cmd::ShowShortcuts, w, cx), cx));
        m.insert(
            "diag",
            self.btn(
                "diag",
                "Copy diagnostics",
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(diag.clone()));
                    this.info("Diagnostics copied", cx);
                },
                cx,
            ),
        );
        // Tauri's one Updates row: the status, Check now, and the switch.
        {
            let st = self.state.read(cx);
            let installable = st.sys.update.as_ref().is_some_and(|u| u.available && !u.manual);
            let installing = st.sys.installing_update;
            let desc = if installing {
                Some("Downloading the update…".to_string())
            } else if st.sys.checking_update {
                Some("Checking…".to_string())
            } else {
                match &st.sys.update {
                    Some(u) if u.available => {
                        Some(format!("noxx {} is available{}", u.version.clone().unwrap_or_default(), if u.manual { " · get it from the download page" } else { "" }))
                    }
                    Some(u) => Some(format!("You're up to date ({})", u.current)),
                    None => None,
                }
            };
            let on = st.prefs.updates_auto;
            let check = if installable {
                self.button("upd-install", None, Some(if installing { "Updating…" } else { "Update now" }.into()), Kind::Accent, 36.0, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.install_update(cx))))
            } else {
                self.button("upd-now", None, Some("Check now".into()), Kind::OnRaised, 36.0, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.check_update(cx))))
            };
            let act: Act = Rc::new(move |this, _, cx| this.set_prefs(cx, |p| p.updates_auto = !on));
            let sw = self.switch_el("upd-auto", on, act, cx);
            let mut ctl = Ctl::right(div().flex().items_center().gap(px(14.0)).child(check).child(sw));
            if let Some(d) = desc {
                ctl = ctl.desc(d);
            }
            m.insert("updates", ctl);
        }
        m
    }

    pub(super) fn custom_themes_ctls(&mut self, _cx: &mut Context<Self>) -> Ctls {
        let mut m = Ctls::new();
        m.insert("themes-info", Ctl::text());
        m
    }
}

/// Android: the document picker hands back a copy in the app's cache folder, which the
/// system may clear at any time. Move it under the data folder (`<data>/media`), keeping
/// one banner and one background (the previous one is removed), and drop the import
/// folder. A fresh name each time, so the background bake sees a new path.
#[cfg(target_os = "android")]
fn keep_picked(picked: &std::path::Path, banner: bool) -> Option<std::path::PathBuf> {
    let dir = crate::system::paths::data_dir()?.join("media");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("keep picked image: {e}");
        return None;
    }
    let prefix = if banner { "banner-" } else { "background-" };
    if let Ok(old) = std::fs::read_dir(&dir) {
        for e in old.flatten() {
            if e.file_name().to_string_lossy().starts_with(prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let ext = picked.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let kept = dir.join(format!("{prefix}{stamp}{ext}"));
    let moved = std::fs::rename(picked, &kept).or_else(|_| std::fs::copy(picked, &kept).map(|_| ()));
    // GpuiPathPicker imports into `<cache>/gpui-import-<uuid>/<name>`.
    if let Some(parent) = picked.parent().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("gpui-import-"))) {
        let _ = std::fs::remove_dir_all(parent);
    }
    match moved {
        Ok(()) => Some(kept),
        Err(e) => {
            log::warn!("keep picked image: {e}");
            None
        }
    }
}

/// An animation speed choice, in percent (a seg value must be `Copy + PartialEq`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Speed(u32);
