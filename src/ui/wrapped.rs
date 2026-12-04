//! noxx Wrapped: a week, month, year or all of your listening. The page is a dashboard:
//! a hero over the blurred cover of your #1 song with its drifting glow, gauges, top songs
//! and artists, when you listen, genres and records. "Play story" tells the same numbers
//! one slide at a time, each over its own cover's blur and glow, moving on by itself.
//! Icon badges are Material shapes (shapes.rs) that slowly turn and morph.

use super::ambient::{Orb, OrbState, orb_canvas, orb_pad, orb_pixels, orbs, shade};
use super::shapes::{PROFILES, outline};
use super::widgets::{avatar, cover, empty_state, soft_shadow, tiny};
use super::{Layout, ListSrc, NoxxApp, Route};
use crate::app_state::Load;
use crate::assets::icon;
use crate::model::{WrapPeriod, Wrapped, fmt_date, fmt_hour, fmt_thousands, plural};
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a story slide stays before the next one.
const SLIDE_MS: u64 = 7000;
/// Wrapped's cards are rounder than the rest of noxx.
const TILE_R: f32 = 24.0;

// Shapes (shapes::NAMES order).
const SOFT_BURST: usize = 0;
const PUFFY_SQUARE: usize = 3;
const SUNNY: usize = 13;
const COOKIE_9: usize = 17;
const COOKIE_12: usize = 18;
const CLOVER_4: usize = 19;
const CLOVER_8: usize = 20;
const FLOWER: usize = 21;

/// The page's own state.
#[derive(Default)]
pub struct WrapUi {
    pub period: WrapPeriod,
    /// How many periods back (0 = this week / month / year).
    pub back: u32,
    /// The story's slide while it is open.
    pub story: Option<usize>,
    /// Bumped on every slide change (replays the slide's entrance, restarts its timer).
    pub slide_gen: u64,
    /// Slides in the open story (for the timer).
    slides: usize,
    /// The pointer is on the story: its timer waits.
    held: bool,
    /// Cover colours and blurs by URL, and the one baking.
    art: HashMap<String, Arc<Art>>,
    pending: Option<String>,
    /// The drifting glows by host, and when they were drawn.
    glows: HashMap<&'static str, (Arc<RenderImage>, Instant)>,
    /// The glows' clock.
    t0: Option<Instant>,
    old: Vec<Arc<RenderImage>>,
}

/// A cover's two colours and a heavily blurred copy (a backdrop).
pub struct Art {
    pair: (u32, u32),
    blur: Option<Arc<RenderImage>>,
}

pub fn period_of(s: &str) -> WrapPeriod {
    match s {
        "week" => WrapPeriod::Week,
        "month" => WrapPeriod::Month,
        "all" => WrapPeriod::All,
        _ => WrapPeriod::Year,
    }
}

const PERIODS: [(WrapPeriod, &str); 4] =
    [(WrapPeriod::Week, "Week"), (WrapPeriod::Month, "Month"), (WrapPeriod::Year, "Year"), (WrapPeriod::All, "All time")];

/// A readable tint of a cover colour: light on dark themes, deep on light ones.
fn tint(hex: u32, light: bool) -> Hsla {
    let (h, s, _) = crate::palette::hex_to_hsl(hex);
    let s = if s < 8.0 { 0.0 } else { s.clamp(45.0, 80.0) };
    c(crate::palette::hsl_to_hex(h, s, if light { 38.0 } else { 76.0 }))
}

/// What sits on a filled `tint`.
fn on_tint(light: bool) -> Hsla {
    if light { c(0xFFFFFF) } else { c(0x111114) }
}

/// A number counting up from zero when it appears (at once with motion off).
fn count_up(id: impl Into<ElementId>, n: u64, size: f32, weight: FontWeight, color: Hsla) -> AnyElement {
    let ms = if motion::ui_motion() { 1200 } else { 1 };
    div()
        .text_size(tx(size))
        .line_height(tx(size * 1.04))
        .font_weight(weight)
        .text_color(color)
        .with_animation(id, Animation::new(Duration::from_millis(ms)).with_easing(motion::ease), move |d, t| {
            d.child(fmt_thousands((n as f64 * t as f64).round() as u64))
        })
        .into_any_element()
}

/// The `k`-th item of a list entering: a delay, then the move.
fn stagger(k: usize, delay0: u64) -> Animation {
    if !motion::ui_motion() {
        return Animation::new(Duration::from_millis(1));
    }
    let delay = delay0 + 70 * k as u64;
    let ms = delay + 340;
    let start = delay as f32 / ms as f32;
    Animation::new(Duration::from_millis(ms)).with_easing(move |t| if t <= start { 0.0 } else { motion::ease((t - start) / (1.0 - start)) })
}

/// Rise and fade in (`k` orders the elements of one view).
fn enter<E>(el: E, id: impl Into<ElementId>, k: usize) -> AnyElement
where
    E: IntoElement + Styled + AnimationExt + 'static,
{
    el.with_animation(id, stagger(k, 60), |d, t| d.opacity(t).mt(px(16.0 * (1.0 - t)))).into_any_element()
}

/// "3 days 4 hours", "2 hours 5 minutes", "45 minutes".
fn fmt_long(minutes: u64) -> String {
    let h = minutes / 60;
    if h >= 48 {
        format!("{} days {}", h / 24, plural((h % 24) as usize, "hour", "hours"))
    } else if h >= 1 {
        format!("{} {}", plural(h as usize, "hour", "hours"), plural((minutes % 60) as usize, "minute", "minutes"))
    } else {
        plural(minutes as usize, "minute", "minutes")
    }
}

/// The hour with the most listening.
fn peak_hour(w: &Wrapped) -> Option<usize> {
    let (h, m) = w.hours.iter().enumerate().max_by_key(|(h, m)| (**m, std::cmp::Reverse(*h)))?;
    (*m > 0).then_some(h)
}

fn time_of_day(h: usize) -> &'static str {
    match h {
        5..=11 => "morning",
        12..=16 => "afternoon",
        17..=21 => "evening",
        _ => "late-night",
    }
}

/// Share of the minutes between 10 pm and 4 am, 0..1.
fn night_share(w: &Wrapped) -> f32 {
    let all: u64 = w.hours.iter().sum();
    let night: u64 = [22, 23, 0, 1, 2, 3].iter().filter_map(|h| w.hours.get(*h)).sum();
    if all == 0 { 0.0 } else { night as f32 / all as f32 }
}

fn type_icon(key: &str) -> IconName {
    match key {
        "owl" => IconName::Moon,
        "loyal" => IconName::Crown,
        "repeat" => IconName::Repeat,
        "early" => IconName::Sunrise,
        "explorer" => IconName::Telescope,
        "hunter" => IconName::Target,
        "fresh" => IconName::Sparkles,
        _ => IconName::Disc3,
    }
}

fn pt(x: f32, y: f32) -> Point<Pixels> {
    point(gpui_kit::px(x), gpui_kit::px(y))
}

/// A Material shape filled with `fill` and a glyph on it, slowly turning and breathing
/// between shapes `a` and `b` (the icon containers of Material 3 Expressive).
#[allow(clippy::too_many_arguments)]
fn shape_badge(id: impl Into<ElementId>, a: usize, b: usize, size: f32, fill: Hsla, glyph: IconName, glyph_color: Hsla, glyph_size: f32) -> AnyElement {
    let live = motion::ui_motion();
    let anim = if live { Animation::new(Duration::from_millis(16_000)).repeat() } else { Animation::new(Duration::from_millis(1)) };
    let (a, b) = (a.min(PROFILES.len() - 1), b.min(PROFILES.len() - 1));
    div()
        .size(px(size))
        .flex_none()
        .relative()
        .with_animation(id, anim, move |d, t| {
            let (rot, e) = if live { (t * TAU, super::shapes::ease(0.5 - 0.5 * (t * TAU * 2.0).cos())) } else { (0.0, 0.0) };
            d.child(
                canvas(
                    |_, _, _| (),
                    move |bnd, _, window, _| {
                        let s = f32::from(bnd.size.width);
                        let (cx0, cy0) = (f32::from(bnd.origin.x) + s / 2.0, f32::from(bnd.origin.y) + s / 2.0);
                        let pts = outline(&PROFILES[a], &PROFILES[b], e, cx0, cy0, s / 2.0, rot, 120);
                        let mut p = PathBuilder::fill();
                        for (i, (x, y)) in pts.iter().enumerate() {
                            if i == 0 {
                                p.move_to(pt(*x, *y));
                            } else {
                                p.line_to(pt(*x, *y));
                            }
                        }
                        p.close();
                        if let Ok(path) = p.build() {
                            window.paint_path(path, fill);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, glyph_size, glyph_color)),
            )
        })
        .into_any_element()
}

/// A round gauge filling to `frac` (a gap at the bottom, round caps), like a system
/// monitor's; the track in `track`, the value in `color`.
fn gauge(id: impl Into<ElementId>, frac: f32, size: f32, stroke: f32, color: Hsla, track: Hsla, glyph: Option<(IconName, Hsla)>) -> AnyElement {
    let ms = if motion::ui_motion() { 1100 } else { 1 };
    let frac = frac.clamp(0.0, 1.0);
    div()
        .size(px(size))
        .flex_none()
        .relative()
        .with_animation(id, Animation::new(Duration::from_millis(ms)).with_easing(motion::ease), move |d, t| {
            d.child(
                canvas(
                    |_, _, _| (),
                    move |bnd, _, window, _| {
                        let s = f32::from(bnd.size.width);
                        let (cx0, cy0) = (f32::from(bnd.origin.x) + s / 2.0, f32::from(bnd.origin.y) + s / 2.0);
                        let r = s / 2.0 - stroke / 2.0;
                        // 300° of sweep, opening at the bottom.
                        let sweep = TAU * 300.0 / 360.0;
                        let start = FRAC_PI_2 + (TAU - sweep) / 2.0;
                        let arc = |from: f32, len: f32| -> Vec<(f32, f32)> {
                            let n = ((len / TAU) * 96.0).ceil().max(2.0) as usize;
                            (0..=n).map(|k| {
                                let a = from + len * k as f32 / n as f32;
                                (cx0 + r * a.cos(), cy0 + r * a.sin())
                            })
                            .collect()
                        };
                        super::covers::stroke_line(window, &arc(start, sweep), stroke, false, track);
                        let v = sweep * frac * t;
                        if v > 0.01 {
                            super::covers::stroke_line(window, &arc(start, v), stroke, false, color);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
        })
        .children(glyph.map(|(g, col)| {
            div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(icon(g, size * 0.36, col))
        }))
        .into_any_element()
}

/// Bars that grow in one after the other; the biggest in `lit`.
fn bars(id: (&'static str, u64), values: &[(String, u64)], h: f32, lit: Hsla, rest: Hsla, label_every: usize, label: Hsla) -> AnyElement {
    let max = values.iter().map(|v| v.1).max().unwrap_or(0).max(1);
    let top = values.iter().position(|v| v.1 == max && max > 0);
    let gap = if values.len() > 16 { 4.0 } else { 8.0 };
    let mut row = div().w_full().h(px(h)).flex().items_end().gap(px(gap));
    let mut labels = div().w_full().flex().gap(px(gap));
    let n = values.len().max(1);
    for (i, (name, v)) in values.iter().enumerate() {
        let frac = (*v as f32 / max as f32).max(if *v > 0 { 0.06 } else { 0.03 });
        let color = if Some(i) == top { lit } else { rest };
        let k = i * 12 / n;
        row = row.child(
            div().flex_1().min_w_0().h_full().flex().items_end().child(
                div()
                    .w_full()
                    .rounded(rx(if values.len() > 16 { 4.0 } else { 8.0 }))
                    .bg(color)
                    .with_animation((id.0, id.1 << 8 | i as u64), stagger(k, 0), move |d, t| d.h(relative(frac * t))),
            ),
        );
        let show = label_every <= 1 || i % label_every == 0 || i + 1 == values.len();
        labels = labels.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_center()
                .text_size(tx(11.5))
                .text_color(if Some(i) == top { c(TEXT) } else { label })
                .when(show, |d| d.child(name.clone())),
        );
    }
    div().w_full().flex().flex_col().gap(px(10.0)).child(row).child(labels).into_any_element()
}

/// A labelled share: a thick pill bar that fills in.
fn share_row(id: (&'static str, u64), k: usize, name: &str, pct: u32, fill: Hsla) -> AnyElement {
    let frac = pct as f32 / 100.0;
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(tx(14.0))
                .child(div().min_w_0().truncate().text_color(c(TEXT)).child(name.to_string()))
                .child(div().flex_none().text_color(c(DIM)).child(format!("{pct}%"))),
        )
        .child(
            div().w_full().h(px(10.0)).rounded(rx(5.0)).bg(c(HIGHEST)).child(
                div()
                    .h_full()
                    .rounded(rx(5.0))
                    .bg(fill)
                    .with_animation((id.0, id.1 << 8 | k as u64), stagger(k * 2, 120), move |d, t| d.w(relative(frac * t))),
            ),
        )
        .into_any_element()
}

/// The 24 hours as a ring of rounded wedges around a circle; the peak in `lit`.
fn radial_clock(id: (&'static str, u64), hours: &[u64], size: f32, lit: Hsla, rest: Hsla, labels: Hsla) -> AnyElement {
    let max = hours.iter().copied().max().unwrap_or(0).max(1) as f32;
    let peak = hours.iter().position(|m| *m as f32 == max);
    let vals: Vec<f32> = hours.iter().map(|m| *m as f32 / max).collect();
    let ms = if motion::ui_motion() { 1200 } else { 1 };
    let face = div().absolute().top_0().left_0().size_full().with_animation(
        id,
        Animation::new(Duration::from_millis(ms)).with_easing(motion::ease),
        move |d, t| {
            let vals = vals.clone();
            d.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, _| {
                        let s = f32::from(b.size.width);
                        let (cx0, cy0) = (f32::from(b.origin.x) + s / 2.0, f32::from(b.origin.y) + s / 2.0);
                        let r0 = s * 0.22;
                        let r1 = s * 0.5;
                        let step = TAU / 24.0;
                        for (i, v) in vals.iter().enumerate() {
                            // Each spoke grows in a little after the one before it.
                            let ti = ((t * 1.6) - i as f32 / 24.0 * 0.6).clamp(0.0, 1.0);
                            let len = r0 + 6.0 + (r1 - r0 - 6.0) * v.max(0.03) * motion::ease(ti);
                            let a = i as f32 * step - FRAC_PI_2;
                            let w = (s * 0.032).max(4.0);
                            let pts = [(cx0 + r0 * a.cos(), cy0 + r0 * a.sin()), (cx0 + len * a.cos(), cy0 + len * a.sin())];
                            super::covers::stroke_line(window, &pts, w, false, if Some(i) == peak { lit } else { rest });
                        }
                    },
                )
                .size_full(),
            )
        },
    );
    let mark = |text: &'static str| div().text_size(tx(11.0)).text_color(labels).child(text);
    div()
        .size(px(size))
        .flex_none()
        .relative()
        .child(face)
        .child(div().absolute().top(px(-20.0)).left_0().right_0().flex().justify_center().child(mark("12 am")))
        .child(div().absolute().bottom(px(-20.0)).left_0().right_0().flex().justify_center().child(mark("12 pm")))
        .child(div().absolute().top_0().bottom_0().right(px(-36.0)).flex().items_center().child(mark("6 am")))
        .child(div().absolute().top_0().bottom_0().left(px(-36.0)).flex().items_center().child(mark("6 pm")))
        .into_any_element()
}

/// A glassy tile over a backdrop.
fn glass() -> Div {
    div().rounded(rx(TILE_R)).bg(c(TEXT).opacity(0.06)).border_1().border_color(ca(SEP))
}

/// A dashboard tile: a shape badge, a title and a caption, then the body.
fn tile(badge: AnyElement, title: &str, sub: String, body: AnyElement) -> Div {
    div()
        .p(px(20.0))
        .rounded(rx(TILE_R))
        .bg(c(RAISED))
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(badge)
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(tx(18.0)).text_color(c(TEXT)).child(title.to_string()))
                        .child(div().text_size(tx(13.0)).text_color(c(DIM)).truncate().child(sub)),
                ),
        )
        .child(body)
}

/// Covers fanned out: the middle one in front and biggest.
fn fan(covers: &[Option<String>], size: f32, id: (&'static str, u64)) -> AnyElement {
    let n = covers.len().min(5);
    if n == 0 {
        return div().into_any_element();
    }
    let mid = n / 2;
    let step = size * 0.52;
    let width = size + step * (n as f32 - 1.0);
    let mut root = div().relative().w(px(width)).h(px(size));
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((i as i32 - mid as i32).abs()));
    for i in order {
        let d = (i as i32 - mid as i32).abs() as f32;
        let s = size * (1.0 - 0.13 * d);
        let x = step * i as f32 + (size - s) / 2.0;
        let y = (size - s) / 2.0;
        let src = covers[i].clone();
        let k = d as usize;
        let r = s * 0.12;
        root = root.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .rounded(rx(r))
                .shadow(soft_shadow())
                .child(cover(src.as_deref(), s, r))
                .with_animation((id.0, id.1 << 8 | i as u64), stagger(k, 140), move |el, t| el.opacity(t).top(px(y + 30.0 * (1.0 - t)))),
        );
    }
    root.into_any_element()
}

impl NoxxApp {
    /// A fully round button (Material pill): filled (`on`) or tonal.
    fn pill(&mut self, key: &str, glyph: Option<IconName>, label: &str, on: bool, h: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let (rest, hover, press, fg) = if on {
            (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), c(ON_ACCENT))
        } else {
            (c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), c(TEXT).opacity(0.22), c(TEXT))
        };
        let mut b = self
            .surface(key.to_string(), rest, hover, press, h / 2.0, cx)
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .pl(px(if glyph.is_some() { 16.0 } else { 20.0 }))
            .pr(px(20.0))
            .text_size(tx(14.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .cursor_pointer();
        if let Some(g) = glyph {
            b = b.child(icon(g, 17.0, fg));
        }
        b.child(label.to_string())
    }

    fn wrap_pick(&mut self, period: WrapPeriod, back: u32, cx: &mut Context<Self>) {
        self.wrap.period = period;
        self.wrap.back = back;
        self.wrap.story = None;
        self.state.update(cx, |s, cx| s.load_wrapped(period, back, cx));
        cx.notify();
    }

    /// Opens, moves or (None) closes the story; a slide moves on after `SLIDE_MS`.
    fn wrap_slide(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        self.wrap.story = to;
        self.wrap.slide_gen += 1;
        if let Some(i) = to {
            let g = self.wrap.slide_gen;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(SLIDE_MS)).await;
                let _ = this.update(cx, |this, cx| this.wrap_auto(g, i, cx));
            })
            .detach();
        }
        cx.notify();
    }

    /// The slide's time is up: on to the next one (once the pointer leaves).
    fn wrap_auto(&mut self, g: u64, i: usize, cx: &mut Context<Self>) {
        if self.wrap.slide_gen != g || self.wrap.story != Some(i) || i + 1 >= self.wrap.slides {
            return;
        }
        if self.wrap.held {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let _ = this.update(cx, |this, cx| this.wrap_auto(g, i, cx));
            })
            .detach();
            return;
        }
        self.wrap_slide(Some(i + 1), cx);
    }

    /// A cover's colours and blur, baked once on a worker from the image cache.
    fn wrap_art(&mut self, src: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<Arc<Art>> {
        let src = src?;
        let url = super::images::sized(src, 200.0);
        if let Some(a) = self.wrap.art.get(&url) {
            return Some(a.clone());
        }
        if self.wrap.pending.is_some() {
            return None;
        }
        let res: Resource = if url.starts_with("http://") || url.starts_with("https://") {
            Resource::Uri(SharedUri::from(url.clone()))
        } else {
            std::path::PathBuf::from(url.clone()).into()
        };
        let Some(Ok(img)) = self.images.update(cx, |c, cx| c.load(&res, window, cx)) else { return None };
        let isz = img.size(0);
        let bytes = img.as_bytes(0)?.to_vec();
        let (w, h) = (isz.width.0.max(0) as u32, isz.height.0.max(0) as u32);
        self.wrap.pending = Some(url.clone());
        let task = cx.background_executor().spawn(async move { bake_art(w, h, bytes) });
        cx.spawn(async move |this, cx| {
            let baked = task.await;
            let _ = this.update(cx, |this, cx| {
                this.wrap.pending = None;
                let (pair, px) = baked.unwrap_or(((0x8B8B91, 0x6A6A70), None));
                let blur = px.and_then(super::glow::render_image);
                this.wrap.art.insert(url, Arc::new(Art { pair, blur }));
                if this.wrap.art.len() > 48 {
                    let drop: Vec<String> = this.wrap.art.keys().take(16).cloned().collect();
                    for k in drop {
                        if let Some(img) = this.wrap.art.remove(&k).and_then(Arc::into_inner).and_then(|a| a.blur) {
                            this.wrap.old.push(img);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// The noxx glow (orbs in a cover's colours, nowplaying's look), breathing on its
    /// own clock and drifting around `centre` (host px, with the art's width). Still with
    /// motion off or in Performance mode.
    #[allow(clippy::too_many_arguments)]
    fn wrap_glow(
        &mut self,
        key: &'static str,
        host: (f32, f32),
        centre: (f32, f32, f32),
        pair: (u32, u32),
        strength: f32,
        radius: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = &self.state.read(cx).prefs;
        let light = super::glow::is_light(p, self.glow.auto);
        let live = motion::ui_motion() && !p.perf_mode;
        let (hw, hh) = host;
        if hw < 1.0 || hh < 1.0 {
            return None;
        }
        let now = Instant::now();
        let t = if live { now.duration_since(*self.wrap.t0.get_or_insert(now)).as_secs_f32() } else { 1.0 };
        let every = motion::frame().max(Duration::from_millis(33));
        let due = match self.wrap.glows.get(key) {
            None => true,
            Some((_, at)) => live && now.duration_since(*at) >= every,
        };
        let (w, h) = orb_canvas(hw, hh);
        if due {
            let (sx, sy) = (w as f32 / hw, h as f32 / hh);
            let st = OrbState { energy: 0.55 + 0.25 * (t * 1.1).sin() * strength, mid: 0.5 + 0.25 * (t * 0.8 + 1.7).sin() * strength, t };
            let (a, b) = (shade(pair.0, 0.2, light), shade(pair.1, 0.14, light));
            let (cx0, cy0, base) = (centre.0 * sx + 1.0, centre.1 * sy + 1.0, centre.2 * sx);
            let mut o: Vec<Orb> = orbs(&st, 0.8, (cx0, cy0, base), a, b).to_vec();
            // A third, faint orb wandering the other way.
            o.push(Orb {
                x: cx0 - (t * 0.27).cos() * base * 0.9,
                y: cy0 - base * 0.35 + (t * 0.41).sin() * base * 0.3,
                r: base * 0.8,
                alpha: 0.35,
                rgb: b,
            });
            if let Some(img) = super::glow::render_image(orb_pad(orb_pixels(w + 2, h + 2, &o))) {
                if let Some((old, _)) = self.wrap.glows.insert(key, (img, now)) {
                    self.wrap.old.push(old);
                }
            }
        }
        let img_ = self.wrap.glows.get(key)?.0.clone();
        if live {
            motion::request_tick_in(every, window, cx);
        }
        let (tw, th) = (hw / w as f32, hh / h as f32);
        Some(
            div()
                .absolute()
                .top(px(-th))
                .left(px(-tw))
                .w(px(hw + 2.0 * tw))
                .h(px(hh + 2.0 * th))
                .child(img(img_).size_full().object_fit(ObjectFit::Fill).opacity(if light { 0.7 } else { 0.9 }).rounded(rx(radius + tw.min(th))))
                .into_any_element(),
        )
    }

    /// A blurred cover filling its host, sinking into `base` at the bottom.
    /// `radius`: the host's corners (GPUI clips children to a plain rectangle).
    fn wrap_backdrop(art: Option<&Arc<Art>>, alpha: f32, base: Hsla, id: (&'static str, u64), radius: f32) -> Option<AnyElement> {
        let blur = art?.blur.clone()?;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(rx(radius))
                .child(img(blur).size_full().rounded(rx(radius)).object_fit(ObjectFit::Cover).with_animation(id, motion::anim(200), move |d, t| d.opacity(alpha * t)))
                .child(div().absolute().top_0().left_0().size_full().rounded(rx(radius)).bg(linear_gradient(
                    180.0,
                    linear_color_stop(base.opacity(0.2), 0.0),
                    linear_color_stop(base.opacity(0.96), 0.95),
                )))
                .into_any_element(),
        )
    }

    pub(super) fn wrapped_view(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        for old in self.wrap.old.drain(..) {
            let _ = window.drop_image(old);
        }
        let (period, back) = (self.wrap.period, self.wrap.back);
        let load = self.state.read(cx).wrapped.get(&(period, back)).cloned().unwrap_or(Load::Loading);
        let title = match &load {
            Load::Ready(w) => w.title.clone(),
            _ => String::new(),
        };
        let light = super::glow::is_light(&self.state.read(cx).prefs, self.glow.auto);

        // Header: badge, kicker and title; then older / the period / newer.
        let seg = self.segmented("wrap-period", &PERIODS, period, |this, p, _, cx| this.wrap_pick(p, 0, cx), cx);
        let older = self
            .icon_btn("wrap-older", IconName::ChevronLeft, 34.0, 18.0, false, cx)
            .rounded(rx(17.0))
            .when(period == WrapPeriod::All, |d| d.opacity(0.0))
            .tooltip(super::widgets::tip("Earlier"))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.wrap.period != WrapPeriod::All {
                    this.wrap_pick(this.wrap.period, this.wrap.back + 1, cx)
                }
            }));
        let newer = self
            .icon_btn("wrap-newer", IconName::ChevronRight, 34.0, 18.0, false, cx)
            .rounded(rx(17.0))
            .when(back == 0, |d| d.opacity(0.3))
            .tooltip(super::widgets::tip("Later"))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.wrap.back > 0 {
                    this.wrap_pick(this.wrap.period, this.wrap.back - 1, cx)
                }
            }));
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(shape_badge("wrap-head-badge", COOKIE_12, SUNNY, 52.0, c(ACCENT), IconName::Sparkles, c(ON_ACCENT), 22.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(tx(13.0)).text_color(c(DIM)).child("noxx Wrapped"))
                            .child(
                                div()
                                    .text_size(tx(30.0))
                                    .line_height(tx(34.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(c(TEXT))
                                    .child(if title.is_empty() { "Wrapped".to_string() } else { title.clone() }),
                            ),
                    ),
            )
            .child(div().flex().items_center().gap(px(6.0)).child(older).child(seg).child(newer))
            .into_any_element();

        let w = match load {
            Load::Ready(w) => w,
            other => {
                let el = Self::loading_state(&other).unwrap_or_else(|| div().into_any_element());
                return self.page("wrapped", vec![header, el]);
            }
        };
        if w.minutes == 0 && w.plays == 0 {
            let body = match (period, back) {
                (WrapPeriod::All, _) => "Play some music and your Wrapped starts filling in.",
                (_, 0) => "Nothing played yet in this one. Press play and come back later.",
                _ => "No listening was saved for this one.",
            };
            let el = empty_state(IconName::Sparkles, "Nothing to wrap yet", Some(body.to_string()));
            return self.page("wrapped", vec![header, el]);
        }

        let hero_art = self.wrap_art(w.top_songs.first().and_then(|t| t.artwork.as_deref()), window, cx);
        let accent = hero_art.as_ref().map(|a| tint(a.pair.0, light)).unwrap_or(c(ACCENT));
        let on_acc = if hero_art.is_some() { on_tint(light) } else { c(ON_ACCENT) };
        let pkey = (period as u64) << 32 | back as u64;
        let cw = lay.content_w();
        let wide = cw >= 760.0;
        let mut out = vec![header, self.wrap_hero(&w, cw, hero_art.clone(), accent, on_acc, window, cx)];

        let songs = self.wrap_top_songs(&w, accent, on_acc, cx);
        let artists = self.wrap_top_artists(&w, accent, on_acc, cx);
        out.push(
            div()
                .flex()
                .when(!wide, |d| d.flex_col())
                .gap(px(16.0))
                .child(div().flex_1().min_w_0().child(songs))
                .child(div().flex_1().min_w_0().child(artists))
                .into_any_element(),
        );

        let (tl_title, tl_glyph) = match period {
            WrapPeriod::Week | WrapPeriod::Month => ("Day by day", IconName::CalendarDays),
            WrapPeriod::Year => ("Month by month", IconName::Calendar),
            WrapPeriod::All => ("Year by year", IconName::Infinity),
        };
        let every = if w.timeline.len() > 16 { 5 } else { 1 };
        let busiest = w
            .timeline
            .iter()
            .max_by_key(|b| b.1)
            .filter(|b| b.1 > 0)
            .map(|b| match period {
                WrapPeriod::Week => format!("{} was your loudest day", b.0),
                WrapPeriod::Month => format!("The {}{} was your loudest day", b.0, ordinal(&b.0)),
                WrapPeriod::Year => format!("{} was your biggest month", b.0),
                WrapPeriod::All => format!("{} was your biggest year", b.0),
            })
            .unwrap_or_default();
        out.push(enter(
            tile(
                shape_badge(("wrap-tl-b", pkey), CLOVER_4, COOKIE_9, 48.0, accent, tl_glyph, on_acc, 20.0),
                tl_title,
                busiest,
                bars(("wrap-tl", pkey), &w.timeline, 150.0, accent, c(HIGHEST), every, c(MUTE)),
            ),
            ("wrap-tl-in", pkey),
            2,
        ));

        // When, what, where.
        let clock_sub = peak_hour(&w).map(|h| format!("Mostly around {}", fmt_hour(h))).unwrap_or_default();
        let clock = tile(
            shape_badge(("wrap-clock-b", pkey), COOKIE_9, FLOWER, 48.0, accent, IconName::Clock, on_acc, 20.0),
            "Listening clock",
            clock_sub,
            div()
                .flex()
                .justify_center()
                .py(px(26.0))
                .child(radial_clock(("wrap-clock", pkey), &w.hours, 180.0, accent, c(HIGHEST), c(MUTE)))
                .into_any_element(),
        );
        let mut shares = div().flex().flex_col().gap(px(14.0));
        for (k, (name, pct)) in w.genres.iter().enumerate() {
            shares = shares.child(share_row(("wrap-genre", pkey), k, name, *pct, if k == 0 { accent } else { c(BRIGHTER) }));
        }
        if w.genres.is_empty() {
            shares = shares.child(div().text_size(tx(13.0)).text_color(c(DIM)).child("Your songs didn't say their genre."));
        }
        let genres = tile(
            shape_badge(("wrap-genre-b", pkey), FLOWER, CLOVER_8, 48.0, accent, IconName::AudioLines, on_acc, 20.0),
            "Top genres",
            w.genres.first().map(|g| format!("Mostly {}", g.0)).unwrap_or_default(),
            shares.into_any_element(),
        );
        let mut srcs = div().flex().flex_col().gap(px(14.0));
        for (k, (name, pct)) in w.sources.iter().enumerate() {
            srcs = srcs.child(share_row(("wrap-src", pkey), k, name, *pct, if k == 0 { accent } else { c(BRIGHTER) }));
        }
        let sources = tile(
            shape_badge(("wrap-src-b", pkey), PUFFY_SQUARE, COOKIE_12, 48.0, accent, IconName::Radio, on_acc, 20.0),
            "Where it came from",
            w.sources.first().map(|s| format!("{}% from {}", s.1, s.0)).unwrap_or_default(),
            srcs.into_any_element(),
        );
        out.push(
            div()
                .flex()
                .when(!wide, |d| d.flex_col())
                .gap(px(16.0))
                .child(div().flex_1().min_w_0().child(enter(clock, ("wrap-c-in", pkey), 3)))
                .child(div().flex_1().min_w_0().child(enter(genres, ("wrap-g-in", pkey), 4)))
                .child(div().flex_1().min_w_0().child(enter(sources, ("wrap-s-in", pkey), 5)))
                .into_any_element(),
        );

        // Records.
        let shapes = [COOKIE_9, FLOWER, CLOVER_4, SOFT_BURST, COOKIE_12, CLOVER_8];
        let mut facts: Vec<(IconName, &str, String, String)> = Vec::new();
        if let Some((d, m)) = &w.top_day {
            facts.push((IconName::Flame, "Biggest day", fmt_date(d, false), fmt_long(*m)));
        }
        if w.streak > 1 {
            facts.push((IconName::CalendarDays, "Longest streak", plural(w.streak as usize, "day", "days"), "of music in a row".into()));
        }
        if let Some((t, n, d)) = &w.on_repeat {
            facts.push((IconName::Repeat, "On repeat", t.title.clone(), format!("{n} plays on {}", fmt_date(d, false))));
        }
        if period != WrapPeriod::Week {
            if let Some((d, m)) = w.weekdays.iter().enumerate().max_by_key(|(d, m)| (**m, std::cmp::Reverse(*d))).filter(|(_, m)| **m > 0) {
                const DAYS: [&str; 7] = ["Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"];
                facts.push((IconName::Calendar, "Favourite day", DAYS[d].into(), format!("{} in all", fmt_long(*m))));
            }
        }
        if let Some(t) = &w.first_song {
            facts.push((IconName::Play, "First song", t.title.clone(), t.artist.clone()));
        }
        facts.push((IconName::SkipForward, "Skipped", plural(w.skips as usize, "song", "songs"), format!("{} played through", fmt_thousands(w.plays as u64))));
        let facts: Vec<AnyElement> = facts
            .into_iter()
            .enumerate()
            .map(|(k, (g, label, value, sub))| {
                let s = shapes[k % shapes.len()];
                enter(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .p(px(18.0))
                        .rounded(rx(TILE_R))
                        .bg(c(RAISED))
                        .flex()
                        .items_center()
                        .gap(px(16.0))
                        .child(shape_badge(("wrap-fact-b", pkey << 8 | k as u64), s, shapes[(k + 2) % shapes.len()], 56.0, c(HIGHEST), g, accent, 22.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().text_size(tx(12.5)).text_color(c(DIM)).child(label.to_string()))
                                .child(div().text_size(tx(20.0)).text_color(c(TEXT)).truncate().child(value))
                                .child(div().text_size(tx(13.0)).text_color(c(MUTE)).truncate().child(sub)),
                        ),
                    ("wrap-fact", pkey << 8 | k as u64),
                    k + 5,
                )
            })
            .collect();
        out.push(
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(div().text_size(tx(20.0)).text_color(c(TEXT)).child("Records"))
                .child(div().flex().flex_wrap().gap(px(14.0)).children(facts))
                .into_any_element(),
        );
        if w.estimated {
            out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(tx(12.5))
                    .text_color(c(MUTE))
                    .child(icon(IconName::Info, 14.0, c(MUTE)))
                    .child("Plays from before noxx kept count of listening time are counted as heard in full.")
                    .into_any_element(),
            );
        }

        let page = self.page("wrapped", out);
        let story = self.wrap.story.map(|i| self.wrap_story(&w, i, lay, window, cx));
        div().size_full().relative().child(page).children(story).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn wrap_hero(&mut self, w: &Wrapped, cw: f32, art: Option<Arc<Art>>, accent: Hsla, on_acc: Hsla, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pkey = (w.period as u64) << 32 | self.wrap.back as u64;
        let range = if w.from.is_empty() {
            String::new()
        } else if w.from == w.to {
            fmt_date(&w.from, true)
        } else {
            format!("{} – {}", fmt_date(&w.from, false), fmt_date(&w.to, true))
        };
        let wide = cw >= 820.0;
        // The hero is as tall as its content; the glow uses last frame's size.
        let cell = self.cell("wrap-hero");
        let measured = f32::from(cell.get().size.height);
        let h = if measured > 0.0 { measured } else if wide { 380.0 } else { 700.0 };
        let fan_size = if wide { 156.0 } else { 120.0 };
        let covers: Vec<Option<String>> = w.top_songs.iter().take(5).map(|t| t.artwork.clone()).collect();
        let centre = if wide { (cw * 0.75, h * 0.42, fan_size * 1.4) } else { (cw * 0.5, h * 0.8, fan_size * 1.4) };
        let glow = art.as_ref().and_then(|a| self.wrap_glow("hero", (cw, h), centre, a.pair, 0.6, 28.0, window, cx));
        let backdrop = Self::wrap_backdrop(art.as_ref(), 0.5, c(RAISED), ("wrap-hero-bg", pkey), 28.0);

        // Gauges: played through, after dark, the top genre's share.
        let through = w.plays as f32 / (w.plays + w.skips).max(1) as f32;
        let night = night_share(w);
        let genre = w.genres.first().map(|g| (g.1 as f32 / 100.0, g.0.clone()));
        let gauge_row = |k: u64, frac: f32, glyph: IconName, label: String| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(gauge(("wrap-g", pkey << 4 | k), frac, 50.0, 5.0, accent, c(TEXT).opacity(0.14), Some((glyph, c(TEXT)))))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(tx(24.0)).line_height(tx(26.0)).text_color(c(TEXT)).child(format!("{}%", (frac * 100.0).round() as u32)))
                        .child(div().text_size(tx(12.0)).text_color(c(DIM)).child(label)),
                )
        };
        let mut gauges = div()
            .flex()
            .flex_wrap()
            .gap(px(22.0))
            .child(gauge_row(0, through, IconName::Play, "played through".into()))
            .child(gauge_row(1, night, IconName::Moon, "after dark".into()));
        if let Some((f, name)) = genre {
            gauges = gauges.child(gauge_row(2, f, IconName::AudioLines, name.to_lowercase()));
        }

        let story = self
            .pill("wrap-story-btn", Some(IconName::Play), "Play story", true, 44.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.wrap_slide(Some(0), cx)));
        let top = self
            .pill("wrap-play-top", Some(IconName::ListMusic), "Play top songs", false, 44.0, cx)
            .on_click(cx.listener(|this, _, _, cx| {
                let src = ListSrc::Wrapped(this.wrap.period, this.wrap.back);
                this.play_all(&src, false, cx)
            }));
        let (key, name, _) = &w.personality;
        let badge = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .p(px(6.0))
            .pr(px(18.0))
            .rounded(rx(28.0))
            .bg(c(TEXT).opacity(0.08))
            .border_1()
            .border_color(ca(SEP))
            .child(shape_badge(("wrap-type-b", pkey), SOFT_BURST, FLOWER, 40.0, accent, type_icon(key), on_acc, 18.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_size(tx(11.5)).text_color(c(DIM)).child("Your type"))
                    .child(div().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(name.clone())),
            );
        let text = div()
            .when(wide, |d| d.flex_1())
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(enter(div().w_full().truncate().text_size(tx(14.0)).text_color(c(DIM)).child(range), ("wrap-h0", pkey), 0))
            .child(enter(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_x(px(12.0))
                    .child(count_up(("wrap-min", pkey), w.minutes, 84.0, FontWeight::MEDIUM, c(TEXT)))
                    .child(
                        div()
                            .pb(px(12.0))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_size(tx(18.0)).text_color(accent).child("minutes"))
                            .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(format!(
                                "{} plays · {} songs · {} artists",
                                fmt_thousands(w.plays as u64),
                                fmt_thousands(w.songs as u64),
                                fmt_thousands(w.artists as u64)
                            ))),
                    ),
                ("wrap-h1", pkey),
                1,
            ))
            .child(enter(gauges, ("wrap-h2", pkey), 2))
            .child(enter(div().flex().flex_wrap().gap(px(10.0)).pt(px(4.0)).child(story).child(top), ("wrap-h3", pkey), 3));
        div()
            .id("wrap-hero")
            .w_full()
            .relative()
            .rounded(rx(28.0))
            .overflow_hidden()
            .bg(c(RAISED))
            .child(super::widgets::probe(&cell))
            .children(backdrop)
            .children(glow)
            .child(
                div()
                    .relative()
                    .w_full()
                    .p(px(32.0))
                    .flex()
                    .when(!wide, |d| d.flex_col())
                    .gap(px(28.0))
                    .justify_between()
                    .items_center()
                    .child(text)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(22.0))
                            .child(fan(&covers, fan_size, ("wrap-fan", pkey)))
                            .child(enter(badge, ("wrap-badge", pkey), 4)),
                    ),
            )
            .into_any_element()
    }

    fn wrap_top_songs(&mut self, w: &Wrapped, accent: Hsla, on_acc: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let src = ListSrc::Wrapped(w.period, self.wrap.back);
        let pkey = (w.period as u64) << 32 | self.wrap.back as u64;
        let max = w.top_counts.first().map(|c| c.0).unwrap_or(1).max(1);
        let mut list = div().flex().flex_col().gap(px(4.0));
        for (i, t) in w.top_songs.iter().enumerate() {
            let (plays, _) = w.top_counts.get(i).copied().unwrap_or_default();
            let src = src.clone();
            let tm = t.clone();
            let frac = plays as f32 / max as f32;
            let row = self
                .surface(format!("wrap-song-{i}"), c(RAISED).opacity(0.0), c(HOVER), c(HIGHEST), 16.0, cx)
                .h(px(66.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(22.0))
                        .flex_none()
                        .text_size(tx(20.0))
                        .text_color(if i == 0 { accent } else { c(MUTE) })
                        .child((i + 1).to_string()),
                )
                .child(div().rounded(rx(10.0)).shadow(soft_shadow()).child(cover(t.artwork.as_deref(), 48.0, 10.0)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(div().truncate().text_size(tx(15.0)).text_color(c(TEXT)).child(t.title.clone()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(div().min_w_0().max_w(relative(0.55)).truncate().text_size(tx(13.0)).text_color(c(DIM)).child(t.artist.clone()))
                                .child(
                                    div().flex_1().min_w(px(30.0)).h(px(6.0)).rounded(rx(3.0)).bg(c(HIGHEST)).child(
                                        div()
                                            .h_full()
                                            .rounded(rx(3.0))
                                            .bg(if i == 0 { accent } else { c(BRIGHTER) })
                                            .with_animation(("wrap-sbar", pkey << 8 | i as u64), stagger(i, 240), move |d, t| d.w(relative(frac * t))),
                                    ),
                                ),
                        ),
                )
                .child(div().flex_none().w(px(72.0)).text_right().text_size(tx(13.0)).text_color(c(DIM)).child(plural(plays as usize, "play", "plays")))
                .on_click(cx.listener(move |this, _, _, cx| this.play_from(&src, i, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, None, ev.position, cx)));
            list = list.child(enter(row, ("wrap-song-in", pkey << 8 | i as u64), i + 1));
        }
        tile(
            shape_badge(("wrap-songs-b", pkey), COOKIE_9, CLOVER_8, 48.0, accent, IconName::ListMusic, on_acc, 20.0),
            "Top songs",
            format!("{} different songs", fmt_thousands(w.songs as u64)),
            list.into_any_element(),
        )
        .into_any_element()
    }

    fn wrap_top_artists(&mut self, w: &Wrapped, accent: Hsla, on_acc: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let pkey = (w.period as u64) << 32 | self.wrap.back as u64;
        let mut list = div().flex().flex_col().gap(px(4.0));
        for (i, a) in w.top_artists.iter().enumerate() {
            let target = a
                .artist_id
                .clone()
                .filter(|id| id.bytes().all(|b| b.is_ascii_digit()) || id.starts_with("artist:"))
                .unwrap_or_else(|| format!("name:{}", a.name));
            let row = self
                .surface(format!("wrap-artist-{i}"), c(RAISED).opacity(0.0), c(HOVER), c(HIGHEST), 16.0, cx)
                .h(px(66.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(22.0))
                        .flex_none()
                        .text_size(tx(20.0))
                        .text_color(if i == 0 { accent } else { c(MUTE) })
                        .child((i + 1).to_string()),
                )
                .child(div().rounded_full().shadow(soft_shadow()).child(avatar(a.artwork.as_deref(), 48.0)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().truncate().text_size(tx(15.0)).text_color(c(TEXT)).child(a.name.clone()))
                        .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(format!("Most played: {}", a.top_song))),
                )
                .child(div().flex_none().text_size(tx(13.0)).text_color(c(DIM)).child(format!("{} min", fmt_thousands(a.minutes))))
                .on_click(cx.listener(move |this, _, _, cx| this.go(Route::Artist(target.clone()), cx)));
            list = list.child(enter(row, ("wrap-art-in", pkey << 8 | i as u64), i + 1));
        }
        tile(
            shape_badge(("wrap-arts-b", pkey), FLOWER, COOKIE_12, 48.0, accent, IconName::MicVocal, on_acc, 20.0),
            "Top artists",
            format!("{} artists in all", fmt_thousands(w.artists as u64)),
            list.into_any_element(),
        )
        .into_any_element()
    }

    /// Home in Wrapped season (December, and early January for the year before): a
    /// banner over the blurred cover of the year's #1 song that opens the story.
    pub(super) fn wrapped_banner(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use chrono::Datelike;
        let today = chrono::Local::now().date_naive();
        let back = match (today.month(), today.day()) {
            (12, _) => 0,
            (1, ..=15) => 1,
            _ => return None,
        };
        let year = today.year() - back as i32;
        let w = match self.state.read(cx).wrapped.get(&(WrapPeriod::Year, back)) {
            Some(Load::Ready(w)) => Some(w.clone()),
            Some(_) => None,
            None => {
                self.state.update(cx, |s, cx| s.load_wrapped(WrapPeriod::Year, back, cx));
                None
            }
        };
        // Nothing listened this year: no banner.
        if w.as_ref().is_some_and(|w| w.minutes == 0) {
            return None;
        }
        let light = super::glow::is_light(&self.state.read(cx).prefs, self.glow.auto);
        let first = w.as_ref().and_then(|w| w.top_songs.first().and_then(|t| t.artwork.clone()));
        let art = self.wrap_art(first.as_deref(), window, cx);
        let accent = art.as_ref().map(|a| tint(a.pair.0, light)).unwrap_or(c(ACCENT));
        let on_acc = if art.is_some() { on_tint(light) } else { c(ON_ACCENT) };
        let covers: Vec<Option<String>> = w.as_ref().map(|w| w.top_songs.iter().take(3).map(|t| t.artwork.clone()).collect()).unwrap_or_default();
        let sub = w
            .as_ref()
            .map(|w| format!("{} minutes, {} artists and your listening type", fmt_thousands(w.minutes), fmt_thousands(w.artists as u64)))
            .unwrap_or_else(|| "Your top songs, artists and listening type of the year".into());
        let backdrop = Self::wrap_backdrop(art.as_ref(), 0.45, c(RAISED), ("wrap-banner-bg", year as u64), TILE_R);
        let go = self
            .pill("wrap-banner-go", Some(IconName::Play), "Watch", true, 40.0, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_wrapped_story(back, cx)));
        Some(
            div()
                .id("wrap-banner")
                .w_full()
                .h(px(112.0))
                .relative()
                .rounded(rx(TILE_R))
                .overflow_hidden()
                .bg(c(RAISED))
                .cursor_pointer()
                .children(backdrop)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .px(px(22.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(18.0))
                                .child(shape_badge("wrap-banner-b", COOKIE_12, SUNNY, 60.0, accent, IconName::Sparkles, on_acc, 24.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_size(tx(12.5)).text_color(accent).child("noxx Wrapped"))
                                        .child(div().text_size(tx(22.0)).text_color(c(TEXT)).child(format!("Your {year} in music")))
                                        .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(sub)),
                                ),
                        )
                        .child(div().flex().items_center().gap(px(22.0)).child(fan(&covers, 64.0, ("wrap-banner-fan", year as u64))).child(go)),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open_wrapped_story(back, cx)))
                .into_any_element(),
        )
    }

    fn open_wrapped_story(&mut self, back: u32, cx: &mut Context<Self>) {
        self.wrap.period = WrapPeriod::Year;
        self.wrap.back = back;
        if self.route == Route::Wrapped {
            self.state.update(cx, |s, cx| s.load_wrapped(WrapPeriod::Year, back, cx));
        }
        self.go(Route::Wrapped, cx);
        self.wrap_slide(Some(0), cx);
    }

    // ------------------------------------------------------------ the story

    /// The slides this Wrapped has (some need data).
    fn wrap_slides(w: &Wrapped) -> Vec<Slide> {
        let mut v = vec![Slide::Intro, Slide::Minutes];
        if w.first_song.is_some() && w.period != WrapPeriod::Week {
            v.push(Slide::First);
        }
        if !w.genres.is_empty() {
            v.push(Slide::Genre);
        }
        if !w.top_artists.is_empty() {
            v.push(Slide::Artist);
        }
        if !w.top_songs.is_empty() {
            v.push(Slide::Songs);
        }
        if peak_hour(w).is_some() {
            v.push(Slide::Clock);
        }
        if w.on_repeat.is_some() || w.top_day.is_some() {
            v.push(Slide::Records);
        }
        v.push(Slide::Type);
        v.push(Slide::Summary);
        v
    }

    /// The cover a slide is about (its backdrop and glow).
    fn slide_art(w: &Wrapped, s: Slide) -> Option<String> {
        let song = |i: usize| w.top_songs.get(i).and_then(|t| t.artwork.clone());
        match s {
            Slide::First => w.first_song.as_ref().and_then(|t| t.artwork.clone()).or_else(|| song(0)),
            Slide::Artist => w.top_artists.first().and_then(|a| a.artwork.clone()).or_else(|| song(0)),
            Slide::Records => w.on_repeat.as_ref().and_then(|r| r.0.artwork.clone()).or_else(|| song(0)),
            Slide::Genre => song(1).or_else(|| song(0)),
            Slide::Clock => song(2).or_else(|| song(0)),
            Slide::Minutes => song(3).or_else(|| song(0)),
            _ => song(0),
        }
    }

    fn wrap_story(&mut self, w: &Wrapped, i: usize, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let slides = Self::wrap_slides(w);
        self.wrap.slides = slides.len();
        let i = i.min(slides.len() - 1);
        let slide = slides[i];
        let n = slides.len();
        let sgen = self.wrap.slide_gen;
        let light = super::glow::is_light(&self.state.read(cx).prefs, self.glow.auto);
        let src = Self::slide_art(w, slide);
        let art = self.wrap_art(src.as_deref(), window, cx);
        let accent = art.as_ref().map(|a| tint(a.pair.0, light)).unwrap_or(c(ACCENT));
        let on_acc = if art.is_some() { on_tint(light) } else { c(ON_ACCENT) };
        let (hw, hh) = (lay.main_w, lay.body_h);
        let glow = art
            .as_ref()
            .and_then(|a| self.wrap_glow("story", (hw, hh), (hw / 2.0, hh * 0.42, (hh * 0.36).clamp(150.0, 320.0)), a.pair, 1.0, CARD_R, window, cx));
        let backdrop = Self::wrap_backdrop(art.as_ref(), 0.6, c(PANEL), ("wrap-story-bg", sgen), CARD_R);

        // Progress: done ones full, the current one filling over the slide's time.
        let mut progress = div().flex().gap(px(6.0)).w_full();
        for k in 0..n {
            let seg = div().flex_1().h(px(4.0)).rounded(rx(2.0)).bg(c(TEXT).opacity(0.18)).overflow_hidden();
            let seg = if k < i || (k == i && k + 1 == n) {
                seg.child(div().size_full().rounded(rx(2.0)).bg(c(TEXT)))
            } else if k == i {
                let ms = if motion::ui_motion() { SLIDE_MS } else { 1 };
                seg.child(
                    div()
                        .h_full()
                        .rounded(rx(2.0))
                        .bg(c(TEXT))
                        .with_animation(("wrap-prog", sgen), Animation::new(Duration::from_millis(ms)), |d, t| d.w(relative(t))),
                )
            } else {
                seg
            };
            progress = progress.child(seg);
        }
        let close = self
            .icon_btn("wrap-close", IconName::X, 36.0, 18.0, false, cx)
            .rounded(rx(18.0))
            .tooltip(super::widgets::tip("Close (Esc)"))
            .on_click(cx.listener(|this, _, _, cx| this.wrap_slide(None, cx)));
        let top = div()
            .absolute()
            .top(px(18.0))
            .left(px(24.0))
            .right(px(24.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(progress)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(shape_badge("wrap-story-logo", COOKIE_12, SUNNY, 30.0, accent, IconName::Sparkles, on_acc, 14.0))
                            .child(div().text_size(tx(14.0)).text_color(c(TEXT)).child(format!("noxx Wrapped · {}", w.title))),
                    )
                    .child(close),
            );

        let body = self.wrap_slide_body(w, slide, lay, accent, on_acc);
        let body = div()
            .size_full()
            .px(px(40.0))
            .pt(px(90.0))
            .pb(px(if slide == Slide::Summary { 96.0 } else { 46.0 }))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(body);

        // Click the left third for back, anywhere else for next.
        let last = i + 1 == n;
        let back_zone = div()
            .id("wrap-back-zone")
            .absolute()
            .top(px(76.0))
            .left_0()
            .bottom_0()
            .w(relative(0.3))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.wrap_slide(Some(i.saturating_sub(1)), cx)));
        let next_zone = div()
            .id("wrap-next-zone")
            .absolute()
            .top(px(76.0))
            .right_0()
            .bottom_0()
            .w(relative(0.7))
            .when(!last, |d| d.cursor_pointer())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !last {
                    this.wrap_slide(Some(i + 1), cx)
                }
            }));
        let mut root = div()
            .id("wrap-story")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(rx(CARD_R))
            .overflow_hidden()
            .bg(c(PANEL))
            .occlude()
            .on_hover(cx.listener(|this, on: &bool, _, _| this.wrap.held = *on))
            .children(backdrop)
            .children(glow)
            .child(body)
            .child(back_zone)
            .child(next_zone)
            .child(top);
        if last {
            root = root.child(self.wrap_summary_actions(cx));
        }
        root.with_animation("wrap-story-in", motion::anim(200), |d, t| d.opacity(t)).into_any_element()
    }

    fn wrap_summary_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let play = self
            .pill("wrap-sum-play", Some(IconName::Play), "Play your top songs", true, 46.0, cx)
            .on_click(cx.listener(|this, _, _, cx| {
                let src = ListSrc::Wrapped(this.wrap.period, this.wrap.back);
                this.play_all(&src, false, cx);
                this.wrap_slide(None, cx);
            }));
        let again = self
            .pill("wrap-sum-again", Some(IconName::RotateCcw), "Watch again", false, 46.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.wrap_slide(Some(0), cx)));
        let done = self.pill("wrap-sum-done", None, "Done", false, 46.0, cx).on_click(cx.listener(|this, _, _, cx| this.wrap_slide(None, cx)));
        div()
            .absolute()
            .bottom(px(30.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .gap(px(10.0))
            .child(play)
            .child(again)
            .child(done)
            .with_animation("wrap-sum-actions", stagger(6, 200), |d, t| d.opacity(t))
            .into_any_element()
    }

    fn wrap_slide_body(&mut self, w: &Wrapped, slide: Slide, lay: Layout, accent: Hsla, on_acc: Hsla) -> AnyElement {
        let g = self.wrap.slide_gen;
        let id = |k: u64| ("wrap-s", g << 8 | k);
        let maxw = lay.main_w - 80.0;
        let kicker = |s: &str| div().text_size(tx(18.0)).text_color(c(DIM)).text_center().child(s.to_string());
        let big = |s: String, size: f32, color: Hsla| {
            div()
                .max_w(px(maxw))
                .text_size(tx(size))
                .line_height(tx(size * 1.08))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .text_center()
                .child(s)
        };
        let note = |s: String| div().max_w(px(560.0_f32.min(maxw))).text_size(tx(17.0)).line_height(tx(25.0)).text_color(c(DIM)).text_center().child(s);
        let col = || div().flex().flex_col().items_center().gap(px(16.0));
        let art = (lay.body_h * 0.3).clamp(120.0, 250.0);
        // Two soft rings breathing out from the art.
        let rings = |inner: f32, round: bool, child: AnyElement, k: u64| {
            let ring = |n: u64, delay: f32| {
                let pulse = if motion::ui_motion() { Animation::new(Duration::from_millis(2800)).repeat() } else { Animation::new(Duration::from_millis(1)) };
                div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                    div()
                        .size(px(inner))
                        .rounded(if round { rx(inner) } else { rx(inner * 0.14) })
                        .border_2()
                        .border_color(accent)
                        .with_animation(("wrap-ring", g << 12 | k << 4 | n), pulse, move |d, t| {
                            let t = (t + delay) % 1.0;
                            let s = inner * (1.0 + 0.32 * motion::ease(t));
                            d.size(px(s)).rounded(if round { rx(s) } else { rx(s * 0.14) }).opacity(0.5 * (1.0 - t))
                        }),
                )
            };
            div()
                .relative()
                .size(px(inner * 1.4))
                .flex()
                .items_center()
                .justify_center()
                .child(ring(0, 0.0))
                .child(ring(1, 0.5))
                .child(div().rounded(if round { rx(inner) } else { rx(inner * 0.12) }).shadow(soft_shadow()).child(child))
        };

        match slide {
            Slide::Intro => {
                let covers: Vec<Option<String>> = w.top_songs.iter().take(5).map(|t| t.artwork.clone()).collect();
                let sub = match w.period {
                    WrapPeriod::Week => "Your week in music.",
                    WrapPeriod::Month => "Your month in music.",
                    WrapPeriod::Year => "Your year in music.",
                    WrapPeriod::All => "Everything you've played on noxx.",
                };
                col()
                    .gap(px(24.0))
                    .child(fan(&covers, art * 0.85, ("wrap-intro-fan", g)))
                    .child(enter(kicker("noxx Wrapped"), id(1), 3))
                    .child(enter(big(w.title.clone(), 92.0, c(TEXT)), id(2), 4))
                    .child(enter(note(format!("{sub} Ready?")), id(3), 5))
                    .into_any_element()
            }
            Slide::Minutes => {
                let tail = format!("That's {} of music.", fmt_long(w.minutes));
                let through = w.plays as f32 / (w.plays + w.skips).max(1) as f32;
                let stat = |k: u64, frac: f32, glyph: IconName, n: u64, label: &str| {
                    enter(
                        glass()
                            .px(px(18.0))
                            .py(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(gauge(id(30 + k), frac, 46.0, 5.0, accent, c(TEXT).opacity(0.14), Some((glyph, c(TEXT)))))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(count_up(id(10 + k), n, 24.0, FontWeight::MEDIUM, c(TEXT)))
                                    .child(div().text_size(tx(12.5)).text_color(c(DIM)).child(label.to_string())),
                            ),
                        id(20 + k),
                        3 + k as usize,
                    )
                };
                let per_song = if w.songs > 0 { w.plays as f32 / w.songs as f32 / 4.0 } else { 0.0 };
                col()
                    .child(enter(kicker("You listened for"), id(1), 0))
                    .child(count_up(id(2), w.minutes, 132.0, FontWeight::MEDIUM, accent))
                    .child(enter(div().text_size(tx(30.0)).text_color(c(TEXT)).child("minutes"), id(3), 1))
                    .child(enter(note(tail), id(4), 2))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_center()
                            .gap(px(12.0))
                            .pt(px(10.0))
                            .child(stat(0, through, IconName::Play, w.plays as u64, "plays"))
                            .child(stat(1, per_song.min(1.0), IconName::Music, w.songs as u64, "songs"))
                            .child(stat(2, (w.artists as f32 / w.songs.max(1) as f32).min(1.0), IconName::MicVocal, w.artists as u64, "artists")),
                    )
                    .into_any_element()
            }
            Slide::First => {
                let t = w.first_song.clone().unwrap_or_default();
                col()
                    .child(enter(kicker("It all started with"), id(1), 0))
                    .child(enter(rings(art, false, cover(t.artwork.as_deref(), art, art * 0.12), 0), id(2), 1))
                    .child(enter(big(t.title.clone(), 44.0, c(TEXT)), id(3), 2))
                    .child(enter(note(t.artist.clone()), id(4), 3))
                    .into_any_element()
            }
            Slide::Genre => {
                let (top, pct) = w.genres[0].clone();
                let mut c0 = col()
                    .gap(px(8.0))
                    .child(enter(div().child(shape_badge(id(9), FLOWER, CLOVER_8, 96.0, accent, IconName::AudioLines, on_acc, 40.0)), id(8), 0))
                    .child(enter(kicker("Your sound was"), id(1), 1))
                    .child(enter(big(top, 92.0, accent), id(2), 2))
                    .child(enter(note(format!("{pct}% of everything you played")), id(3), 3));
                // The rest, smaller and quieter each step down.
                let mut rest = div().flex().flex_wrap().justify_center().gap(px(10.0)).pt(px(14.0));
                for (k, (name, pct)) in w.genres.iter().enumerate().skip(1).take(4) {
                    rest = rest.child(enter(
                        glass()
                            .rounded(rx(22.0))
                            .h(px(44.0))
                            .px(px(18.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().text_size(tx(16.0)).text_color(c(TEXT)).child(name.clone()))
                            .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(format!("{pct}%"))),
                        id(10 + k as u64),
                        3 + k,
                    ));
                }
                c0 = c0.child(rest);
                c0.into_any_element()
            }
            Slide::Artist => {
                let a = w.top_artists[0].clone();
                let mut others = div().flex().gap(px(18.0)).pt(px(12.0));
                for (k, o) in w.top_artists.iter().enumerate().skip(1) {
                    others = others.child(enter(
                        div()
                            .w(px(88.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.0))
                            .child(avatar(o.artwork.as_deref(), 56.0))
                            .child(div().w_full().truncate().text_center().text_size(tx(13.0)).text_color(c(DIM)).child(format!("{}. {}", k + 1, o.name))),
                        id(10 + k as u64),
                        3 + k,
                    ));
                }
                col()
                    .child(enter(kicker("Your top artist"), id(1), 0))
                    .child(enter(rings(art, true, avatar(a.artwork.as_deref(), art), 0), id(2), 1))
                    .child(enter(big(a.name.clone(), 64.0, c(TEXT)), id(3), 2))
                    .child(enter(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .text_size(tx(17.0))
                            .child(div().text_color(accent).child(format!("{} minutes", fmt_thousands(a.minutes))))
                            .child(div().text_color(c(MUTE)).child("·"))
                            .child(div().text_color(c(DIM)).child(plural(a.plays as usize, "play", "plays"))),
                        id(4),
                        3,
                    ))
                    .child(others)
                    .into_any_element()
            }
            Slide::Songs => {
                let wid = 660.0_f32.min(maxw);
                let first = w.top_songs[0].clone();
                let plays0 = w.top_counts.first().map(|c| c.0).unwrap_or(0);
                let big_art = (art * 0.95).min(wid * 0.42);
                let mut rest = div().flex_1().min_w_0().flex().flex_col().gap(px(10.0));
                for (k, t) in w.top_songs.iter().enumerate().skip(1) {
                    let plays = w.top_counts.get(k).map(|c| c.0).unwrap_or(0);
                    rest = rest.child(enter(
                        glass()
                            .rounded(rx(18.0))
                            .p(px(8.0))
                            .pr(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(div().rounded(rx(10.0)).child(cover(t.artwork.as_deref(), 48.0, 10.0)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().truncate().text_size(tx(15.0)).text_color(c(TEXT)).child(t.title.clone()))
                                    .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(format!("{} · {}", t.artist, plural(plays as usize, "play", "plays")))),
                            )
                            .child(div().flex_none().text_size(tx(22.0)).text_color(c(MUTE)).child((k + 1).to_string())),
                        id(10 + k as u64),
                        2 + k,
                    ));
                }
                col()
                    .gap(px(24.0))
                    .child(enter(kicker("Your top songs"), id(1), 0))
                    .child(
                        div()
                            .w(px(wid))
                            .flex()
                            .items_center()
                            .gap(px(26.0))
                            .child(enter(
                                div()
                                    .w(px(big_art))
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .relative()
                                            .child(div().rounded(rx(big_art * 0.12)).shadow(soft_shadow()).child(cover(first.artwork.as_deref(), big_art, big_art * 0.12)))
                                            .child(div().absolute().top(px(-14.0)).left(px(-14.0)).child(shape_badge(
                                                id(5),
                                                SOFT_BURST,
                                                COOKIE_12,
                                                50.0,
                                                accent,
                                                IconName::Crown,
                                                on_acc,
                                                22.0,
                                            ))),
                                    )
                                    .child(div().truncate().text_size(tx(19.0)).text_color(c(TEXT)).child(first.title.clone()))
                                    .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(format!("{} · {}", first.artist, plural(plays0 as usize, "play", "plays")))),
                                id(2),
                                1,
                            ))
                            .child(rest),
                    )
                    .into_any_element()
            }
            Slide::Clock => {
                let h = peak_hour(w).unwrap_or(0);
                let size = (lay.body_h * 0.36).clamp(180.0, 300.0);
                col()
                    .gap(px(14.0))
                    .child(enter(kicker("Your favourite hour"), id(1), 0))
                    .child(enter(big(fmt_hour(h), 92.0, accent), id(2), 1))
                    .child(enter(note(format!("A true {} listener.", time_of_day(h))), id(3), 2))
                    .child(div().pt(px(30.0)).child(radial_clock(("wrap-s-clock", g), &w.hours, size, accent, c(TEXT).opacity(0.18), c(MUTE))))
                    .into_any_element()
            }
            Slide::Records => {
                let mut tiles: Vec<AnyElement> = Vec::new();
                let rec = |k: u64, a: usize, b: usize, glyph: IconName, label: &str, value: String, sub: String| {
                    glass()
                        .w(px(220.0))
                        .p(px(20.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(shape_badge(id(40 + k), a, b, 56.0, accent, glyph, on_acc, 22.0))
                        .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(label.to_string()))
                        .child(div().text_size(tx(28.0)).text_color(c(TEXT)).truncate().child(value))
                        .child(div().text_size(tx(13.0)).text_color(c(MUTE)).truncate().child(sub))
                };
                if let Some((t, n, d)) = &w.on_repeat {
                    tiles.push(enter(rec(0, COOKIE_9, FLOWER, IconName::Repeat, "On repeat", format!("{n} plays"), format!("{} · {}", t.title, fmt_date(d, false))), id(10), 2));
                }
                if let Some((d, m)) = &w.top_day {
                    tiles.push(enter(rec(1, CLOVER_4, SOFT_BURST, IconName::Flame, "Biggest day", fmt_date(d, false), fmt_long(*m)), id(11), 3));
                }
                if w.streak > 1 {
                    tiles.push(enter(rec(2, COOKIE_12, CLOVER_8, IconName::CalendarDays, "Longest streak", plural(w.streak as usize, "day", "days"), "in a row".into()), id(12), 4));
                }
                col()
                    .gap(px(26.0))
                    .child(enter(kicker("A few records"), id(1), 0))
                    .child(enter(big("You were on one.".into(), 60.0, c(TEXT)), id(2), 1))
                    .child(div().flex().flex_wrap().justify_center().gap(px(14.0)).children(tiles))
                    .into_any_element()
            }
            Slide::Type => {
                let (key, name, blurb) = &w.personality;
                col()
                    .gap(px(18.0))
                    .child(enter(kicker("Your listening type"), id(1), 0))
                    .child(enter(div().child(shape_badge(id(5), SOFT_BURST, FLOWER, 170.0, accent, type_icon(key), on_acc, 72.0)), id(2), 1))
                    .child(enter(big(name.clone(), 72.0, c(TEXT)), id(3), 2))
                    .child(enter(note(blurb.clone()), id(4), 3))
                    .into_any_element()
            }
            Slide::Summary => self.wrap_summary_card(w, lay, accent, on_acc),
        }
    }

    /// The last slide: everything on one card.
    fn wrap_summary_card(&self, w: &Wrapped, lay: Layout, accent: Hsla, on_acc: Hsla) -> AnyElement {
        let g = self.wrap.slide_gen;
        let cw = 620.0_f32.min(lay.main_w - 60.0);
        let line = |k: usize, s: &str, sub: &str, art: Option<&str>, round: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().w(px(14.0)).flex_none().text_size(tx(14.0)).text_color(if k == 1 { accent } else { c(MUTE) }).child(k.to_string()))
                .child(if round { avatar(art, 34.0) } else { cover(art, 34.0, 8.0) })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().text_size(tx(14.0)).text_color(c(TEXT)).child(s.to_string()))
                        .when(!sub.is_empty(), |d| d.child(div().truncate().text_size(tx(12.0)).text_color(c(DIM)).child(sub.to_string()))),
                )
        };
        let mut artists = div().flex_1().min_w_0().flex().flex_col().gap(px(9.0)).child(tiny("Top artists"));
        for (k, a) in w.top_artists.iter().enumerate() {
            artists = artists.child(line(k + 1, &a.name, "", a.artwork.as_deref(), true));
        }
        let mut songs = div().flex_1().min_w_0().flex().flex_col().gap(px(9.0)).child(tiny("Top songs"));
        for (k, t) in w.top_songs.iter().enumerate() {
            songs = songs.child(line(k + 1, &t.title, &t.artist, t.artwork.as_deref(), false));
        }
        let value = |label: &str, v: String, color: Hsla| {
            div()
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .rounded(rx(18.0))
                .bg(c(TEXT).opacity(0.05))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(div().text_size(tx(12.0)).text_color(c(DIM)).child(label.to_string()))
                .child(div().truncate().text_size(tx(24.0)).text_color(color).child(v))
        };
        let covers: Vec<Option<String>> = w.top_songs.iter().take(3).map(|t| t.artwork.clone()).collect();
        let (key, name, _) = &w.personality;
        enter(
            glass()
                .w(px(cw))
                .p(px(24.0))
                .rounded(rx(30.0))
                .bg(c(PANEL).opacity(0.75))
                .shadow(super::widgets::pop_shadow())
                .flex()
                .flex_col()
                .gap(px(20.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(14.0))
                                .child(shape_badge(("wrap-sum-b", g), SOFT_BURST, FLOWER, 58.0, accent, type_icon(key), on_acc, 24.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(format!("noxx Wrapped · {}", w.title)))
                                        .child(div().text_size(tx(28.0)).text_color(c(TEXT)).child(name.clone())),
                                ),
                        )
                        .child(fan(&covers, 64.0, ("wrap-sum-fan", g))),
                )
                .child(div().flex().gap(px(24.0)).child(artists).child(songs))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(value("Minutes", fmt_thousands(w.minutes), accent))
                        .child(value("Plays", fmt_thousands(w.plays as u64), c(TEXT)))
                        .child(value("Top genre", w.genres.first().map(|g| g.0.clone()).unwrap_or_else(|| "—".into()), c(TEXT))),
                ),
            ("wrap-sum", g),
            0,
        )
    }
}

/// "st", "nd", "rd", "th" for a day number.
fn ordinal(day: &str) -> &'static str {
    let n: u32 = day.parse().unwrap_or(0);
    match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

/// A cover (BGRA from the image cache): its two colours and a small blur for a backdrop.
fn bake_art(w: u32, h: u32, bgra: Vec<u8>) -> Option<((u32, u32), Option<(u32, u32, Vec<u8>)>)> {
    let img = image::RgbaImage::from_raw(w, h, bgra)?;
    let small = image::imageops::resize(&img, 48, 48, image::imageops::FilterType::Triangle);
    // The cache keeps BGRA: swap to RGBA for the colours.
    let mut rgba = small.clone();
    for p in rgba.pixels_mut() {
        p.0.swap(0, 2);
    }
    let pair = super::glow::cover_pair(&rgba)?;
    // The blur fades towards the borders: blur with a margin and keep the inside.
    let blur = image::imageops::blur(&small, 5.0);
    let m = 10;
    let inner = image::imageops::crop_imm(&blur, m, m, 48 - 2 * m, 48 - 2 * m).to_image();
    let (bw, bh) = inner.dimensions();
    Some((pair, Some((bw, bh, inner.into_raw()))))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slide {
    Intro,
    Minutes,
    First,
    Genre,
    Artist,
    Songs,
    Clock,
    Records,
    Type,
    Summary,
}

#[cfg(test)]
mod tests {
    use super::{NoxxApp, Slide, fmt_long, night_share, ordinal, peak_hour, period_of};
    use crate::model::{WrapPeriod, Wrapped};

    fn w() -> Wrapped {
        Wrapped { hours: vec![0; 24], ..Default::default() }
    }

    #[test]
    fn slides_follow_the_data() {
        let mut x = w();
        assert_eq!(NoxxApp::wrap_slides(&x), vec![Slide::Intro, Slide::Minutes, Slide::Type, Slide::Summary]);
        x.hours[22] = 30;
        x.genres = vec![("House".into(), 50)];
        x.first_song = Some(Default::default());
        assert!(NoxxApp::wrap_slides(&x).contains(&Slide::First));
        assert!(NoxxApp::wrap_slides(&x).contains(&Slide::Clock));
        x.period = WrapPeriod::Week;
        assert!(!NoxxApp::wrap_slides(&x).contains(&Slide::First));
    }

    #[test]
    fn peaks_shares_and_lengths() {
        let mut x = w();
        assert_eq!(peak_hour(&x), None);
        assert_eq!(night_share(&x), 0.0);
        x.hours[23] = 5;
        x.hours[9] = 5;
        assert_eq!(peak_hour(&x), Some(9));
        assert_eq!(night_share(&x), 0.5);
        assert_eq!(fmt_long(45), "45 minutes");
        assert_eq!(fmt_long(61), "1 hour 1 minute");
        assert_eq!(fmt_long(60 * 50), "2 days 2 hours");
        assert_eq!(period_of("week"), WrapPeriod::Week);
        assert_eq!((ordinal("1"), ordinal("12"), ordinal("22"), ordinal("23")), ("st", "th", "nd", "rd"));
    }
}
