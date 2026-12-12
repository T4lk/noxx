//! The playbar card: cover + title/artist + like, transport + seek bar with
//! hover time, and the right-hand pills (sound, lyrics, mini, queue, volume).

use super::covers::stroke_line;
use super::expressive::{COOKIE_9, SOFT_BURST, TILE_R, shape_badge};
use super::widgets::{Fill, Round, cover, probe, spinner, tip};
use super::{Cmd, Layout, NoxxApp, RightMode, SliderDrag};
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

/// Seek bar geometry: a thick pill track (Material 3 Expressive slider) in a 28 px
/// tall hit area, the played part in the accent up to a round knob, a gap around the
/// knob, then the rest of the track. The track thickens and the knob grows on hover.
pub const SEEK_H: f32 = 28.0;
/// Room at each end for the grown knob.
pub(super) const SEEK_PAD: f32 = 9.0;
/// Track thickness at rest and its growth on hover / while held.
pub(super) const TRACK_W: f32 = 8.0;
pub(super) const TRACK_GROW: f32 = 2.0;
/// Knob radius at rest and its growth on hover / while held.
pub(super) const KNOB_R: f32 = 7.0;
pub(super) const KNOB_GROW: f32 = 2.0;
/// Clear space between the knob and the rest of the track.
pub(super) const KNOB_GAP: f32 = 3.0;

/// Where the rest of the track starts after the played part ending at `x`: past the
/// knob and its gap when there is a knob (`knob_r` > 0), else right at `x`.
pub fn rest_start(x: f32, knob_r: f32, gap: f32) -> f32 {
    if knob_r > 0.0 { x + knob_r + gap } else { x }
}

/// A horizontal pill from `x0` to `x1` (at least as long as it is thick), `w` thick.
pub(super) fn pill_bounds(x0: f32, x1: f32, mid: f32, w: f32) -> Bounds<Pixels> {
    let x1 = x1.max(x0 + w);
    Bounds::new(point(gpui_kit::px(x0), gpui_kit::px(mid - w / 2.0)), size(gpui_kit::px(x1 - x0), gpui_kit::px(w)))
}

/// The player bar's icon buttons: no fill until hovered; `on` = accent fill (a toggled
/// Material icon button). `size` across, the glyph `glyph`.
fn pb_round(size: f32, glyph: f32, on: bool) -> Round {
    Round::new(size, glyph).fill(Fill::wash(0.0, 0.08, 0.14)).on(on)
}

/// A transport button `size` across with a `glyph` px icon: a tonal accent fill with the
/// glyph in the accent when on (shuffle, repeat).
fn ctrl_round(on: bool, (size, glyph): (f32, f32)) -> Round {
    let r = Round::new(size, glyph);
    if on { r.fill(Fill::ink(c(ACCENT), 0.16, 0.22, 0.3)).fg(c(ACCENT)) } else { r.fill(Fill::wash(0.0, 0.08, 0.14)) }
}

/// A transport row's sizes: play, then (button, glyph) for previous / next and for
/// shuffle / repeat. `spread` lays the row across the whole width; `strong` draws the
/// skip glyphs in the text colour instead of dim.
#[derive(Clone, Copy)]
pub struct Transport {
    pub play: f32,
    pub skip: (f32, f32),
    pub toggle: (f32, f32),
    pub spread: bool,
    pub strong: bool,
}

impl Transport {
    /// The usual row: 40 px buttons around a `play` px play button.
    pub fn new(play: f32) -> Self {
        Transport { play, skip: (40.0, 18.0), toggle: (40.0, 18.0), spread: false, strong: false }
    }

    /// The phone's Now Playing: big, thumb-sized buttons across the width.
    pub fn phone() -> Self {
        Transport { play: 76.0, skip: (56.0, 30.0), toggle: (48.0, 22.0), spread: true, strong: true }
    }
}

impl NoxxApp {
    /// The like heart for `t` on a round button `r` (the heart is `r.glyph` px): the
    /// outline in `r`'s glyph colours, filled in the accent while liked. A tap toggles it
    /// (and goes no further, so it works inside a tappable bar).
    pub fn heart_btn(&mut self, key: &str, t: &crate::model::TrackRow, r: Round, cx: &mut Context<Self>) -> Stateful<Div> {
        let liked = self.state.read(cx).is_liked(&t.key);
        let fg = if liked {
            c(ACCENT)
        } else if self.is_hover(key) {
            r.fg.1
        } else {
            r.fg.0
        };
        let tl = t.clone();
        self.round_surface(key.to_string(), r, cx)
            .child(crate::assets::heart(liked, r.glyph, fg))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let t = tl.clone();
                this.state.update(cx, |s, cx| s.toggle_like(&t, cx))
            }))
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
        let target = self
            .seek_preview
            .unwrap_or(if has { pos as f32 / dur as f32 } else { 0.0 })
            .clamp(0.0, 1.0);
        let phase = self.fx.wavy_phase;
        let dragging = self.seek_preview.is_some();
        if wavy && has {
            self.fx.use_wavy(dragging);
        }
        let cell = self.cell(key);
        let cell_move = cell.clone();
        let held = self.drag.as_ref().is_some_and(|d| d.key.as_ref() == key);
        let hovered = self.seek_hover.is_some() || held;
        let (shown, knob_t) = self.fx.seek_step(key, target, dragging, hovered && has);
        let frac = target;
        let fill_col = c(ACCENT);
        let track_col = c(HIGHEST);
        let k = scale();
        let bar = canvas(
            move |_, _, _| (),
            move |b, _, window, _| {
                let u = |v: f32| v * k;
                let h = f32::from(b.size.height);
                let w = f32::from(b.size.width);
                let left = f32::from(b.left());
                let mid = f32::from(b.top()) + h / 2.0;
                let (x0, x1) = (left + u(SEEK_PAD), left + w - u(SEEK_PAD));
                let x = x0 + shown * (x1 - x0);
                let line = u(TRACK_W + TRACK_GROW * knob_t);
                let r = if knob { u(KNOB_R + KNOB_GROW * knob_t) } else { 0.0 };
                // The rest of the track, from past the knob to the end.
                let from = rest_start(x, r, u(KNOB_GAP));
                if dots && x1 - from > line / 2.0 {
                    window.paint_quad(fill(pill_bounds(from.max(x0), x1, mid, line), track_col).corner_radii(gpui_kit::px(line / 2.0)));
                }
                // The played part: a pill, or a wave whose ends sit on the midline.
                if x > x0 + u(1.0) {
                    if wavy {
                        let pts = wave_points(x0 + line / 2.0, x.max(x0 + line / 2.0), mid, h / 2.0, k, phase);
                        stroke_line(window, &pts, line, false, fill_col);
                    } else {
                        window.paint_quad(fill(pill_bounds(x0, x, mid, line), fill_col).corner_radii(gpui_kit::px(line / 2.0)));
                    }
                }
                // The knob, never with "Progress bar knob" off.
                if knob {
                    window.paint_quad(
                        fill(Bounds::new(point(gpui_kit::px(x - r), gpui_kit::px(mid - r)), size(gpui_kit::px(2.0 * r), gpui_kit::px(2.0 * r))), fill_col)
                            .corner_radii(gpui_kit::px(r)),
                    );
                }
            },
        )
        .size_full();
        let hover_tip = self.seek_hover.filter(|_| has).map(|f| {
            div()
                .absolute()
                .bottom(px(SEEK_H + 4.0))
                .left(relative(f))
                .ml(px(-28.0))
                .w(px(56.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(9.0))
                        .py(px(3.0))
                        .rounded(rx(11.0))
                        .bg(c(HIGHEST))
                        .shadow(super::widgets::soft_shadow())
                        .text_size(tx(11.5))
                        .font_weight(FontWeight::MEDIUM)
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
        // Nothing to seek without a track.
        let seek_drag = Rc::new(move |this: &mut NoxxApp, cx: &mut Context<NoxxApp>| {
            this.state.read(cx).player.current.as_ref()?;
            Some(SliderDrag {
                key: key.into(),
                lo: 0.0,
                hi: 1.0,
                step: 0.0,
                vertical: false,
                live: live.clone(),
                commit: Some(commit.clone()),
                last: frac,
            })
        });
        let seek_drag2 = seek_drag.clone();
        div()
            .id(key)
            .h(px(SEEK_H))
            .when_some(width, |d, w| d.w(px(w)))
            .when(width.is_none(), |d| d.flex_1())
            .min_w_0()
            .relative()
            .cursor_pointer()
            .child(probe(&cell))
            .child(super::touch::touch_slider(key.into(), move |this, cx| seek_drag(this, cx), cx))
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
                    if let Some(d) = seek_drag2(this, cx) {
                        this.begin_drag(d, ev.position, cx);
                    }
                }),
            )
            .into_any_element()
    }

    /// Play/pause: a shape badge in the accent (a nine-lobed cookie breathing into a
    /// soft burst as it slowly turns), lighter on hover, deeper while pressed.
    pub fn play_button(&mut self, key: &str, size: f32, cx: &mut Context<Self>) -> AnyElement {
        self.play_button_with(key, size, size * 0.4, cx)
    }

    /// [`Self::play_button`] with a `glyph` px icon.
    pub fn play_button_with(&mut self, key: &str, size: f32, glyph_px: f32, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let (playing, loading) = (st.player.playing, st.player.loading);
        let glyph = if playing { IconName::Pause } else { IconName::Play };
        let busy = loading && playing;
        let fillc = if self.is_pressed(key) {
            c(ACCENT_PRESS)
        } else if self.is_hover(key) {
            c(ACCENT_HOVER)
        } else {
            c(ACCENT)
        };
        let badge = shape_badge(
            SharedString::from(format!("{key}-shape")),
            COOKIE_9,
            SOFT_BURST,
            size,
            fillc,
            glyph,
            if busy { c(ON_ACCENT).opacity(0.0) } else { c(ON_ACCENT) },
            glyph_px,
        );
        let clear = c(ACCENT).opacity(0.0);
        self.surface(key.to_string(), clear, clear, clear, size / 2.0, cx)
            .size(px(size))
            .flex_none()
            .cursor_pointer()
            .child(badge)
            .when(busy, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(spinner(SharedString::from(format!("{key}-spin")), size * 0.4, c(ON_ACCENT))),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_play(cx))))
            .into_any_element()
    }

    pub fn transport(&mut self, prefix: &str, play_size: f32, cx: &mut Context<Self>) -> AnyElement {
        self.transport_with(prefix, Transport::new(play_size), cx)
    }

    /// Shuffle, previous, play, next, repeat at the sizes of `look`.
    pub fn transport_with(&mut self, prefix: &str, look: Transport, cx: &mut Context<Self>) -> AnyElement {
        let (shuffle, repeat) = {
            let p = &self.state.read(cx).player;
            (p.shuffle, p.repeat)
        };
        let skip = |r: Round| if look.strong { r.fg(c(TEXT)) } else { r };
        let shuffle_b = self
            .round_btn(format!("{prefix}-shuffle"), IconName::Shuffle, ctrl_round(shuffle, look.toggle), cx)
            .tooltip(tip("Shuffle (H)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_shuffle(cx))));
        let prev = self
            .round_btn(format!("{prefix}-prev"), IconName::SkipBack, skip(ctrl_round(false, look.skip)), cx)
            .tooltip(tip("Previous (Ctrl+←)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.prev(cx))));
        let play = self.play_button(&format!("{prefix}-play"), look.play, cx);
        let next = self
            .round_btn(format!("{prefix}-next"), IconName::SkipForward, skip(ctrl_round(false, look.skip)), cx)
            .tooltip(tip("Next (Ctrl+→)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.next(cx))));
        let repeat_b = self
            .round_btn(format!("{prefix}-repeat"), if repeat == Repeat::One { IconName::Repeat1 } else { IconName::Repeat }, ctrl_round(repeat != Repeat::Off, look.toggle), cx)
            .tooltip(tip("Repeat (R)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.cycle_repeat(cx))));
        div()
            .flex()
            .items_center()
            .map(|d| if look.spread { d.w_full().justify_between() } else { d.justify_center().gap(px(10.0)) })
            .child(shuffle_b)
            .child(prev)
            .child(play)
            .child(next)
            .child(repeat_b)
            .into_any_element()
    }

    /// The volume slider: a thick pill track filling in the accent, thicker with a
    /// round knob while hovered or held. The wheel steps it, a double-click resets it.
    fn volume_pill(&mut self, value: f32, width: f32, cx: &mut Context<Self>) -> AnyElement {
        const KEY: &str = "volume";
        let cell = self.cell(KEY);
        let held = self.drag.as_ref().is_some_and(|d| d.key.as_ref() == KEY);
        let hot = self.is_hover(KEY) || held;
        let frac = (value / 100.0).clamp(0.0, 1.0);
        let track = if hot { 10.0 } else { 8.0 };
        let knob = 16.0;
        let set: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = Rc::new(|this, v, cx| this.state.update(cx, |s, cx| s.set_volume(v, cx)));
        let (set_wheel, set_reset) = (set.clone(), set.clone());
        let vol_drag = Rc::new(move || SliderDrag { key: KEY.into(), lo: 0.0, hi: 100.0, step: 1.0, vertical: false, live: set.clone(), commit: None, last: value });
        let vol_drag2 = vol_drag.clone();
        div()
            .id(KEY)
            .w(px(width))
            .h(px(24.0))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .cursor_pointer()
            .child(probe(&cell))
            .child(super::touch::touch_slider(KEY.into(), move |_, _| Some(vol_drag()), cx))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if *h {
                    this.hover = Some(KEY.into());
                } else if this.is_hover(KEY) {
                    this.hover = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        set_reset(this, 100.0, cx);
                        return;
                    }
                    this.begin_drag(vol_drag2(), ev.position, cx);
                }),
            )
            // The wheel steps the volume by 5 (Tauri app.js:2977).
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(gpui_kit::px(20.0)).y);
                if dy == 0.0 {
                    return;
                }
                set_wheel(this, (value + 5.0 * dy.signum()).clamp(0.0, 100.0), cx);
                cx.stop_propagation();
            }))
            .child(
                div().w_full().h(px(track)).rounded(rx(track / 2.0)).bg(c(HIGHEST)).relative().child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .min_w(px(track))
                        .w(relative(frac))
                        .rounded(rx(track / 2.0))
                        .bg(c(ACCENT))
                        .when(frac <= 0.0, |d| d.opacity(0.0)),
                ),
            )
            .when(hot, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px((24.0 - knob) / 2.0))
                        .left(relative(frac))
                        .ml(px(-knob * frac))
                        .size(px(knob))
                        .rounded(rx(knob / 2.0))
                        .bg(c(ACCENT))
                        .border_2()
                        .border_color(c(RAISED)),
                )
            })
            .into_any_element()
    }

    pub(super) fn playbar(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if lay.compact {
            return self.mini_bar(window, cx);
        }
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
        let shaped = st.prefs.m3_cover;
        // Narrow windows give the title room: the slider shortens, then the track menu,
        // the mini player button and the volume slider go (the mute button stays).
        let roomy = lay.vw >= 1180.0;
        let wide = lay.vw >= 1000.0;

        // ---- left
        let left = {
            let art_t = cur.clone();
            let art = cur.as_ref().and_then(|t| t.artwork.as_deref());
            let frac = if dur > 0 { pos as f32 / dur as f32 } else { 0.0 };
            let cover_el = div()
                .id("pb-cover")
                .cursor_pointer()
                .when(!shaped, |d| d.rounded(rx(16.0)).shadow(super::widgets::soft_shadow()))
                .child(if shaped { self.bar_cover(art, frac, window, cx) } else { cover(art, 60.0, 16.0) })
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
                        .gap(px(3.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(tx(16.0))
                                .line_height(tx(20.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(c(TEXT))
                                .child(t.title.clone()),
                        )
                        .child(
                            div().flex().min_w_0().child(
                                div()
                                    .id("pb-artist")
                                    .truncate()
                                    .text_size(tx(13.5))
                                    .font_weight(FontWeight::LIGHT)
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
                    .text_color(c(MUTE_TEXT))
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
                        self.heart_btn("pb-like", &t2, pb_round(38.0, 18.0, false), cx)
                            .tooltip(tip(if liked { "Remove from likes (L)" } else { "Add to likes (L)" })),
                    )
                    .when(wide, |d| d.child(
                        self.round_btn("pb-more", IconName::Ellipsis, pb_round(38.0, 18.0, false), cx)
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                let p = ev.position();
                                this.open_track_menu(&tm, None, point(p.x, p.y - gpui_kit::px(330.0)), cx)
                            })),
                    ));
            }
            row
        };

        // ---- centre
        let center_w = (lay.vw * 0.38).clamp(300.0, 560.0);
        let center = div()
            .w(px(center_w))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(0.0))
            .child(self.transport("pb", 50.0, cx))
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
            .round_btn("pb-sound", IconName::SlidersHorizontal, pb_round(38.0, 18.0, false), cx)
            .when(sound_changed || sleeping, |d| {
                d.child(div().absolute().top(px(6.0)).right(px(6.0)).size(px(7.0)).rounded_full().bg(c(ACCENT)))
            })
            .child(self.sound_anchor())
            .tooltip(tip("Sound"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sound_panel(cx)));
        let lyrics = self
            .round_btn("pb-lyrics", IconName::Music, pb_round(38.0, 18.0, right_mode == RightMode::Lyrics), cx)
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
            .round_btn("pb-mini", IconName::PictureInPicture2, pb_round(38.0, 18.0, mini_open), cx)
            .tooltip(tip(if mini_open { "Close mini player" } else { "Mini player" }))
            .on_click(cx.listener(|this, _, _, cx| super::mini::toggle(&this.state, cx)));
        let queue = self
            .round_btn("pb-queue", IconName::ListMusic, pb_round(38.0, 18.0, right_mode == RightMode::Queue), cx)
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
            .round_btn("pb-mute", vol_icon, pb_round(38.0, 18.0, false), cx)
            .tooltip(tip("Mute (M)"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_mute(cx))));
        let vol = wide.then(|| self.volume_pill(volume, if roomy { 96.0 } else { 72.0 }, cx));
        let right = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.0))
            .children(viz)
            .child(sound)
            .child(lyrics)
            .when(roomy, |d| d.child(mini))
            .child(queue)
            .child(mute)
            .children(vol);

        div()
            .flex_none()
            .mx(px(12.0))
            .mb(px(12.0))
            .h(px(NOW_H))
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .shadow(super::widgets::soft_shadow())
            .pl(px(if shaped { 10.0 } else { 16.0 }))
            .pr(px(18.0))
            .flex()
            .items_center()
            .gap(px(18.0))
            .child(left)
            .child(center)
            .child(right)
            .into_any_element()
    }

    /// The compact mini player: cover, title and artist, like, play/pause and next over a
    /// thin progress line along its bottom edge. A tap anywhere but the buttons opens Now
    /// Playing; a swipe sideways skips (left: next, right: previous), a swipe up opens it.
    fn mini_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const SWIPE_X: &str = "mb-swipe-x";
        const SWIPE_Y: &str = "mb-swipe-y";
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let dur = st.player.duration_ms;
        let pos = self
            .seek_preview
            .map(|f| (f * dur as f32) as u64)
            .unwrap_or_else(|| st.player.position_now());
        let frac = if dur > 0 && cur.is_some() { (pos as f32 / dur as f32).clamp(0.0, 1.0) } else { 0.0 };
        let text = match &cur {
            Some(t) => div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .truncate()
                        .text_size(tx(14.5))
                        .line_height(tx(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child(t.title.clone()),
                )
                .child(div().truncate().text_size(tx(12.5)).text_color(c(DIM)).child(t.artist.clone())),
            None => div().flex_1().min_w_0().text_size(tx(13.5)).text_color(c(MUTE_TEXT)).child("Nothing playing"),
        };
        // The buttons keep their taps to themselves (the bar behind opens Now Playing).
        let controls = cur.as_ref().map(|t| {
            let like = self.heart_btn("mb-like", t, pb_round(40.0, 20.0, false), cx);
            let play = self.play_button_with("mb-play", 40.0, 18.0, cx);
            let next = self
                .round_btn("mb-next", IconName::SkipForward, pb_round(40.0, 20.0, false), cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.next(cx))));
            div()
                .id("mb-ctrls")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(like)
                .child(play)
                .child(next)
        });
        // "Shaped cover in the bottom bar": the bar's turning, morphing shape.
        let art = cur.as_ref().and_then(|t| t.artwork.as_deref());
        // Where Now Playing's cover grows from when it opens.
        let art_cell = self.cell("mb-cover");
        let art_el = div()
            .relative()
            .flex_none()
            .child(probe(&art_cell))
            .child(if self.state.read(cx).prefs.m3_cover { self.mini_cover(art, 44.0, window, cx) } else { cover(art, 44.0, 10.0) });
        // Along the card's bottom edge, the whole width (the card's rounding clips it).
        let line = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(3.0))
            .bg(c(TEXT).opacity(0.1))
            .child(div().h_full().w(relative(frac)).bg(c(ACCENT)));
        // The swipes: the card's contents follow a sideways finger and fade as they go;
        // up lifts them a little toward the page they open.
        let has = cur.is_some();
        let dx = self.swipe_at(SWIPE_X);
        let dy = self.swipe_at(SWIPE_Y).min(0.0);
        let bar_w = f32::from(self.cell("mb").get().size.width) / scale().max(0.01);
        let fade = if bar_w > 0.0 { (1.0 - dx.abs() / bar_w).clamp(0.0, 1.0) } else { 1.0 };
        let skip = super::touch::swipe(
            SWIPE_X,
            super::touch::Axis::X,
            move |this, _, cx| this.state.read(cx).player.current.is_some(),
            move |this, r, _, cx| {
                let w = f32::from(this.cell("mb").get().size.width) / scale().max(0.01);
                let dir = if r.past(-1.0, w * 0.25, 800.0) {
                    -1.0
                } else if r.past(1.0, w * 0.25, 800.0) {
                    1.0
                } else {
                    super::touch::settle_swipe(SWIPE_X, 0.0, 200);
                    return;
                };
                this.swipe_then(SWIPE_X, dir * w, 160, cx, move |this, cx| {
                    this.state.update(cx, |s, cx| if dir < 0.0 { s.next(cx) } else { s.prev(cx) })
                });
            },
            cx,
        );
        let open = super::touch::swipe(
            SWIPE_Y,
            super::touch::Axis::Y,
            |_, _, _| true,
            |this, r, _, cx| {
                if r.past(-1.0, 40.0, 600.0) {
                    super::touch::reset_swipe(SWIPE_Y);
                    if this.route != super::Route::NowPlaying {
                        this.go(super::Route::NowPlaying, cx);
                    }
                } else {
                    super::touch::settle_swipe(SWIPE_Y, 0.0, 200);
                }
            },
            cx,
        );
        let bar_cell = self.cell("mb");
        // A light tonal card on the page's surface (the dock has no fill of its own), so
        // it reads as one tap target without a slab behind it.
        let bar = self
            .surface("mb", c(TEXT).opacity(0.07), c(TEXT).opacity(0.1), c(TEXT).opacity(0.14), 14.0, cx)
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.toggle_now_playing(cx)))
            .child(probe(&bar_cell))
            .child(skip)
            .child(open)
            .child(
                div()
                    .size_full()
                    .relative()
                    .left(px(dx))
                    .top(px(dy * 0.25))
                    .opacity(fade)
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .pl(px(8.0))
                    .pr(px(4.0))
                    .child(art_el)
                    .child(text)
                    .children(controls),
            )
            .when(has, |d| d.child(line));
        div()
            .flex_none()
            .h(px(COMPACT_NOW_H))
            .px(px(8.0))
            .pt(px(4.0))
            .pb(px(2.0))
            .child(bar)
            .into_any_element()
    }
}

fn time_label(ms: u64, show: bool) -> Div {
    div()
        .w(px(40.0))
        .flex_none()
        .flex()
        .justify_center()
        .text_size(tx(12.5))
        .font_weight(FontWeight::LIGHT)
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

    #[test]
    fn the_rest_of_the_track_clears_the_knob() {
        assert_eq!(super::rest_start(100.0, 0.0, 3.0), 100.0);
        assert_eq!(super::rest_start(100.0, 8.5, 3.0), 111.5);
    }
}
