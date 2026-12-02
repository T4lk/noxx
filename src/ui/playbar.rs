//! The playbar card: cover + title/artist + like, transport + seek bar with
//! hover time, and the right-hand pills (sound, lyrics, mini, queue, volume).

use super::covers::stroke_line;
use super::widgets::{cover, probe, spinner, tip};
use super::{Cmd, Layout, NoxxApp, RightMode, Route, SettingsTab, SliderDrag};
use crate::assets::icon;
use crate::model::{Repeat, fmt_time};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::rc::Rc;

/// Points of the played part of a wavy seek bar from `x0` to `xk` (app.js drawWave):
/// 42 px wavelength, amplitude min(5, half height - 6) easing in over the first
/// wavelength, a 10 px fade-in and a 12 px flatten into the knob so both ends sit on
/// the midline, sampled every 2 px. `k` is the UI scale; `half_h` the half bar height.
pub fn wave_points(x0: f32, xk: f32, cy: f32, half_h: f32, k: f32, phase: f32) -> Vec<(f32, f32)> {
    let len = (xk - x0).max(0.0);
    let u = |v: f32| v * k;
    let amp = u((half_h / k - 6.0).clamp(0.0, 5.0)) * (len / u(42.0)).min(1.0);
    let kk = std::f32::consts::TAU / u(42.0);
    let mut pts = vec![(x0, cy)];
    let mut d = 0.0;
    while d < len {
        let env = (d / u(10.0)).min((len - d) / u(12.0)).clamp(0.0, 1.0);
        pts.push((x0 + d, cy + amp * env * (kk * d - phase).sin()));
        d += u(2.0);
    }
    pts.push((xk, cy));
    pts
}

impl NoxxApp {
    /// A transport button: dim, TEXT with a dot under it when on.
    fn ctrl_btn(&mut self, key: &str, glyph: IconName, on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let hovered = self.is_hover(key);
        let fg = if on || hovered { c(TEXT) } else { c(DIM) };
        self.surface(key.to_string(), c(FIELD).opacity(0.0), c(HOVER), c(HIGHEST), 9.0, cx)
            .size(px(34.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(glyph, 17.0, fg))
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(2.0))
                        .left(px(15.0))
                        .size(px(4.0))
                        .rounded_full()
                        .bg(c(ACCENT)),
                )
            })
    }

    /// The seek bar: solid played part, dotted rest, knob, hover time.
    pub fn seek_bar(&mut self, key: &'static str, width: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let dur = st.player.duration_ms.max(1);
        let pos = st.player.position_now();
        let has = st.player.current.is_some();
        let knob = st.prefs.progress_knob;
        let dots = st.prefs.progress_bg;
        let wavy = st.prefs.wavy_progress;
        let frac = self
            .seek_preview
            .unwrap_or(if has { pos as f32 / dur as f32 } else { 0.0 })
            .clamp(0.0, 1.0);
        let phase = self.fx.wavy_phase;
        if wavy && has {
            self.fx.use_wavy(self.seek_preview.is_some());
        }
        let cell = self.cell(key);
        let cell_move = cell.clone();
        let held = self.drag.as_ref().is_some_and(|d| d.key.as_ref() == key);
        let hovered = self.seek_hover.is_some() || held;
        let played = c(ACCENT);
        let rest = c(TEXT).opacity(0.4);
        let k = scale();
        let bar = canvas(
            move |_, _, _| (),
            move |b, _, window, _| {
                let h = f32::from(b.size.height);
                let w = f32::from(b.size.width);
                let x0 = f32::from(b.left());
                let cy = f32::from(b.top()) + h / 2.0;
                let line = if hovered { 5.0 } else { 4.0 } * k;
                let xk = x0 + w * frac;
                if dots {
                    let step = 6.0 * k;
                    let r = 1.5 * k;
                    let mut x = xk + step;
                    while x < x0 + w - r {
                        window.paint_quad(
                            fill(
                                Bounds::new(point(gpui_kit::px(x - r), gpui_kit::px(cy - r)), size(gpui_kit::px(2.0 * r), gpui_kit::px(2.0 * r))),
                                rest,
                            )
                            .corner_radii(gpui_kit::px(r)),
                        );
                        x += step;
                    }
                }
                if frac > 0.0 && wavy && xk - x0 > 1.0 {
                    let pts = wave_points(x0, xk, cy, h / 2.0, k, phase);
                    stroke_line(window, &pts, line, false, played.opacity(0.95));
                } else if frac > 0.0 {
                    window.paint_quad(
                        fill(
                            Bounds::new(point(gpui_kit::px(x0), gpui_kit::px(cy - line / 2.0)), size(gpui_kit::px((xk - x0).max(line)), gpui_kit::px(line))),
                            played,
                        )
                        .corner_radii(gpui_kit::px(line / 2.0)),
                    );
                }
                if knob || hovered {
                    let r = if hovered { 7.0 } else { 5.5 } * k;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(gpui_kit::px(xk - r), gpui_kit::px(cy - r)), size(gpui_kit::px(2.0 * r), gpui_kit::px(2.0 * r))),
                            played,
                        )
                        .corner_radii(gpui_kit::px(r)),
                    );
                }
            },
        )
        .size_full();
        let hover_tip = self.seek_hover.filter(|_| has).map(|f| {
            div()
                .absolute()
                .bottom(px(22.0))
                .left(relative(f))
                .ml(px(-22.0))
                .w(px(44.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(rx(7.0))
                        .bg(c(HIGHEST))
                        .text_size(tx(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(TEXT))
                        .child(fmt_time((f * dur as f32) as u64)),
                )
        });
        let commit: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = Rc::new(|this, v, cx| {
            this.seek_preview = None;
            let dur = this.state.read(cx).player.duration_ms;
            this.state.update(cx, |s, cx| s.seek((v * dur as f32) as u64, cx));
        });
        let live: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = Rc::new(|this, v, _| {
            this.seek_preview = Some(v);
        });
        div()
            .id(key)
            .h(px(20.0))
            .when_some(width, |d, w| d.w(px(w)))
            .when(width.is_none(), |d| d.flex_1())
            .min_w_0()
            .relative()
            .cursor_pointer()
            .child(probe(&cell))
            .child(bar)
            .children(hover_tip)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if !*h {
                    this.seek_hover = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let b = cell_move.get();
                let w = f32::from(b.size.width).max(1.0);
                this.seek_hover = Some(((f32::from(ev.position.x) - f32::from(b.left())) / w).clamp(0.0, 1.0));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if this.state.read(cx).player.current.is_none() {
                        return;
                    }
                    this.begin_drag(
                        SliderDrag {
                            key: key.into(),
                            lo: 0.0,
                            hi: 1.0,
                            step: 0.0,
                            vertical: false,
                            live: live.clone(),
                            commit: Some(commit.clone()),
                            last: frac,
                        },
                        ev.position,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }

    /// Play/pause: an accent circle.
    pub fn play_button(&mut self, key: &str, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let (playing, loading) = (st.player.playing, st.player.loading);
        let glyph = if playing { IconName::Pause } else { IconName::Play };
        let inner: AnyElement = if loading && playing {
            spinner(SharedString::from(format!("{key}-spin")), size * 0.45, c(ON_ACCENT))
        } else {
            icon(glyph, size * 0.45, c(ON_ACCENT)).into_any_element()
        };
        self.surface(key.to_string(), c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), size / 2.0, cx)
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(inner)
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_play(cx))))
            .into_any_element()
    }

    pub fn transport(&mut self, prefix: &str, play_size: f32, cx: &mut Context<Self>) -> AnyElement {
        let (shuffle, repeat) = {
            let p = &self.state.read(cx).player;
            (p.shuffle, p.repeat)
        };
        let shuffle_b = self
            .ctrl_btn(&format!("{prefix}-shuffle"), IconName::Shuffle, shuffle, cx)
            .tooltip(tip("Shuffle (H)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_shuffle(cx))));
        let prev = self
            .ctrl_btn(&format!("{prefix}-prev"), IconName::SkipBack, false, cx)
            .tooltip(tip("Previous (Ctrl+←)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.prev(cx))));
        let play = self.play_button(&format!("{prefix}-play"), play_size, cx);
        let next = self
            .ctrl_btn(&format!("{prefix}-next"), IconName::SkipForward, false, cx)
            .tooltip(tip("Next (Ctrl+→)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.next(cx))));
        let repeat_b = self
            .ctrl_btn(
                &format!("{prefix}-repeat"),
                if repeat == Repeat::One { IconName::Repeat1 } else { IconName::Repeat },
                repeat != Repeat::Off,
                cx,
            )
            .tooltip(tip("Repeat (R)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.cycle_repeat(cx))));
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(14.0))
            .child(shuffle_b)
            .child(prev)
            .child(play)
            .child(next)
            .child(repeat_b)
            .into_any_element()
    }

    pub(super) fn playbar(&mut self, lay: Layout, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let liked = cur.as_ref().is_some_and(|t| st.is_liked(&t.key));
        let pos = self
            .seek_preview
            .map(|f| (f * st.player.duration_ms as f32) as u64)
            .unwrap_or_else(|| st.player.position_now());
        let dur = st.player.duration_ms;
        let volume = st.player.volume;
        let sound_changed = !st.prefs.sound.is_default();
        let sleeping = st.sleep.is_some();

        // ---- left
        let left = {
            let art_t = cur.clone();
            let art = cur.as_ref().and_then(|t| t.artwork.as_deref());
            let shaped = self.state.read(cx).prefs.m3_cover;
            let frac = if dur > 0 { pos as f32 / dur as f32 } else { 0.0 };
            let cover_el = div()
                .id("pb-cover")
                .cursor_pointer()
                .when(!shaped, |d| d.rounded(rx(9.0)).shadow(super::widgets::soft_shadow()))
                .child(if shaped { self.bar_cover(art, frac, cx) } else { cover(art, 52.0, 9.0) })
                .tooltip(tip("Now playing"))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_now_playing(cx)));
            let text = match &cur {
                Some(t) => {
                    let at = t.clone();
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(tx(15.0))
                                .font_weight(FontWeight::BOLD)
                                .child(t.title.clone()),
                        )
                        .child(
                            div().flex().min_w_0().child(
                                div()
                                    .id("pb-artist")
                                    .truncate()
                                    .text_size(tx(13.5))
                                    .text_color(c(DIM))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(c(TEXT)).underline())
                                    .child(t.artist.clone())
                                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::GoArtist(at.clone()), w, cx))),
                            ),
                        )
                        .into_any_element()
                }
                None => div()
                    .flex_1()
                    .text_size(tx(13.5))
                    .text_color(c(MUTE))
                    .child("Nothing playing")
                    .into_any_element(),
            };
            let mut row = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(cover_el)
                .child(text);
            if let Some(t) = art_t {
                let t2 = t.clone();
                let tm = t.clone();
                row = row
                    .child(
                        self.icon_btn("pb-like", IconName::Heart, 34.0, 17.0, false, cx)
                            .when(liked, |d| d.child(div().absolute().size_full().flex().items_center().justify_center().child(icon(IconName::Heart, 17.0, c(ACCENT)))))
                            .tooltip(tip(if liked { "Remove from likes (L)" } else { "Add to likes (L)" }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let t = t2.clone();
                                this.state.update(cx, |s, cx| s.toggle_like(&t, cx))
                            })),
                    )
                    .child(
                        self.icon_btn("pb-more", IconName::Ellipsis, 34.0, 17.0, false, cx)
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                let p = ev.position();
                                this.open_track_menu(&tm, None, point(p.x, p.y - gpui_kit::px(330.0)), cx)
                            })),
                    );
            }
            row
        };

        // ---- centre
        let center_w = (lay.vw * 0.40).clamp(340.0, 560.0);
        let center = div()
            .w(px(center_w))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.0))
            .child(self.transport("pb", 38.0, cx))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(time_label(pos, cur.is_some()))
                    .child(self.seek_bar("seek", None, cx))
                    .child(time_label(dur, cur.is_some())),
            );

        // ---- right
        let viz = self.bar_viz(cx);
        let right_mode = self.right;
        let sound = self
            .icon_btn("pb-sound", IconName::SlidersHorizontal, 34.0, 17.0, false, cx)
            .when(sound_changed || sleeping, |d| {
                d.child(div().absolute().top(px(5.0)).right(px(5.0)).size(px(6.0)).rounded_full().bg(c(ACCENT)))
            })
            .tooltip(tip("Sound"))
            .on_click(cx.listener(|this, _, _, cx| this.go(Route::Settings(SettingsTab::Sound), cx)));
        let lyrics = self
            .icon_btn("pb-lyrics", IconName::Music, 34.0, 17.0, right_mode == RightMode::Lyrics, cx)
            .tooltip(tip("Lyrics"))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.layout(window, cx).right_w == 0.0 {
                    let on = !this.tv;
                    this.set_tv(on, window, cx);
                } else {
                    this.set_right(RightMode::Lyrics, cx)
                }
            }));
        let mini_open = super::mini::is_open(cx);
        let mini = self
            .icon_btn("pb-mini", IconName::PictureInPicture2, 34.0, 17.0, mini_open, cx)
            .tooltip(tip(if mini_open { "Close mini player" } else { "Mini player" }))
            .on_click(cx.listener(|this, _, _, cx| super::mini::toggle(&this.state, cx)));
        let queue = self
            .icon_btn("pb-queue", IconName::ListMusic, 34.0, 17.0, right_mode == RightMode::Queue, cx)
            .tooltip(tip("Queue"))
            .on_click(cx.listener(|this, _, _, cx| this.set_right(RightMode::Queue, cx)));
        let vol_icon = if volume <= 0.0 {
            IconName::VolumeX
        } else if volume < 34.0 {
            IconName::Volume
        } else if volume < 67.0 {
            IconName::Volume1
        } else {
            IconName::Volume2
        };
        let mute = self
            .icon_btn("pb-mute", vol_icon, 34.0, 17.0, false, cx)
            .tooltip(tip("Mute (M)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_mute(cx))));
        let vol = self.slider(
            "volume",
            volume,
            0.0,
            100.0,
            1.0,
            None,
            Some(100.0),
            |this, v, cx| this.state.update(cx, |s, cx| s.set_volume(v, cx)),
            cx,
        );
        let right = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .children(viz)
            .child(sound)
            .child(lyrics)
            .child(mini)
            .child(queue)
            .child(mute)
            .child(vol);

        div()
            .flex_none()
            .mx(px(12.0))
            .mb(px(12.0))
            .h(px(NOW_H))
            .rounded(rx(CARD_R))
            .bg(c(FIELD))
            .shadow(super::widgets::ring())
            .pl(px(12.0))
            .pr(px(16.0))
            .flex()
            .items_center()
            .gap(px(16.0))
            .child(left)
            .child(center)
            .child(right)
    }
}

fn time_label(ms: u64, show: bool) -> Div {
    div()
        .w(px(40.0))
        .flex_none()
        .flex()
        .justify_center()
        .text_size(tx(12.5))
        .text_color(c(DIM))
        .child(if show { fmt_time(ms) } else { "-:--".into() })
}

#[cfg(test)]
mod tests {
    use super::wave_points;

    #[test]
    fn wave_ends_sit_on_the_midline_and_stay_within_amplitude() {
        let pts = wave_points(0.0, 300.0, 10.0, 10.0, 1.0, 1.3);
        assert_eq!(pts.first(), Some(&(0.0, 10.0)));
        assert_eq!(pts.last(), Some(&(300.0, 10.0)));
        // half height 10 -> amplitude min(5, 4) = 4
        let peak = pts.iter().map(|p| (p.1 - 10.0).abs()).fold(0.0, f32::max);
        assert!(peak <= 4.0 + 1e-4 && peak > 3.5, "peak {peak}");
        // 2 px steps
        assert_eq!(pts.len(), 152);
    }

    #[test]
    fn wave_has_a_42px_wavelength_and_moves_with_phase() {
        let a = wave_points(0.0, 400.0, 0.0, 12.0, 1.0, 0.0);
        let at = |pts: &[(f32, f32)], x: f32| pts[(x / 2.0) as usize + 1].1;
        assert!((at(&a, 100.0) - at(&a, 142.0)).abs() < 0.05);
        let b = wave_points(0.0, 400.0, 0.0, 12.0, 1.0, 1.0);
        assert!((at(&a, 100.0) - at(&b, 100.0)).abs() > 0.1);
    }

    #[test]
    fn short_bars_flatten_and_scale_follows_ui_scale() {
        let short = wave_points(0.0, 8.0, 0.0, 12.0, 1.0, 0.5);
        assert!(short.iter().all(|p| p.1.abs() < 1.5));
        let big = wave_points(0.0, 600.0, 0.0, 24.0, 2.0, 0.0);
        let peak = big.iter().map(|p| p.1.abs()).fold(0.0, f32::max);
        assert!(peak <= 10.0 + 1e-4 && peak > 8.0, "peak {peak}");
    }
}
