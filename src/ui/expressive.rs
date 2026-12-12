//! The Expressive look's building blocks (Material 3 Expressive, end-4 style): shape
//! badges that turn and morph, round gauges, pill buttons, tiles, glass, fanned covers,
//! bars and the rise-and-fade entrances. Every page builds on these.

use super::NoxxApp;
use super::shapes::{PROFILES, outline};
use super::widgets::{cover, soft_shadow};
use crate::assets::icon;
use crate::model::fmt_thousands;
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

/// Tiles (cards that hold a section).
pub const TILE_R: f32 = 24.0;

// Shapes (shapes::NAMES order).
pub const SOFT_BURST: usize = 0;
pub const PUFFY_SQUARE: usize = 3;
pub const SUNNY: usize = 13;
pub const COOKIE_9: usize = 17;
pub const COOKIE_12: usize = 18;
pub const CLOVER_4: usize = 19;
pub const CLOVER_8: usize = 20;
pub const FLOWER: usize = 21;

/// A readable tint of a cover colour: light on dark themes, deep on light ones. Grey
/// in the black-and-white look (theme intensity ~0), which has no colour anywhere.
pub fn tint(hex: u32, light: bool) -> Hsla {
    let (h, s, _) = crate::palette::hex_to_hsl(hex);
    let s = if s < 8.0 || crate::theme::is_mono() { 0.0 } else { s.clamp(45.0, 80.0) };
    c(crate::palette::hsl_to_hex(h, s, if light { 38.0 } else { 76.0 }))
}

/// What sits on a filled `tint`.
pub fn on_tint(light: bool) -> Hsla {
    if light { c(0xFFFFFF) } else { c(0x111114) }
}

/// A number counting up from zero when it appears (at once with motion off).
pub fn count_up(id: impl Into<ElementId>, n: u64, size: f32, weight: FontWeight, color: Hsla) -> AnyElement {
    let ms = if motion::ui_motion() { motion::scaled(1200) } else { 1 };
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
pub fn stagger(k: usize, delay0: u64) -> Animation {
    if !motion::ui_motion() {
        return Animation::new(Duration::from_millis(1));
    }
    let delay = motion::scaled(delay0 + 70 * k as u64);
    let ms = delay + motion::scaled(340);
    let start = delay as f32 / ms as f32;
    Animation::new(Duration::from_millis(ms)).with_easing(move |t| if t <= start { 0.0 } else { motion::ease((t - start) / (1.0 - start)) })
}

/// Rise and fade in (`k` orders the elements of one view).
pub fn enter<E>(el: E, id: impl Into<ElementId>, k: usize) -> AnyElement
where
    E: IntoElement + Styled + AnimationExt + 'static,
{
    el.with_animation(id, stagger(k, 60), |d, t| d.opacity(t).mt(px(16.0 * (1.0 - t)))).into_any_element()
}

pub fn pt(x: f32, y: f32) -> Point<Pixels> {
    point(gpui_kit::px(x), gpui_kit::px(y))
}

/// A Material shape filled with `fill` and a glyph on it, slowly turning and breathing
/// between shapes `a` and `b` (the icon containers of Material 3 Expressive).
#[allow(clippy::too_many_arguments)]
pub fn shape_badge(id: impl Into<ElementId>, a: usize, b: usize, size: f32, fill: Hsla, glyph: IconName, glyph_color: Hsla, glyph_size: f32) -> AnyElement {
    let live = motion::shapes_move();
    let anim = if live { Animation::new(Duration::from_millis(motion::scaled(16_000))).repeat() } else { Animation::new(Duration::from_millis(1)) };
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
pub fn gauge(id: impl Into<ElementId>, frac: f32, size: f32, stroke: f32, color: Hsla, track: Hsla, glyph: Option<(IconName, Hsla)>) -> AnyElement {
    let ms = if motion::ui_motion() { motion::scaled(1100) } else { 1 };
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
pub fn bars(id: (&'static str, u64), values: &[(String, u64)], h: f32, lit: Hsla, rest: Hsla, label_every: usize, label: Hsla) -> AnyElement {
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
pub fn share_row(id: (&'static str, u64), k: usize, name: &str, pct: u32, fill: Hsla) -> AnyElement {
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
pub fn radial_clock(id: (&'static str, u64), hours: &[u64], size: f32, lit: Hsla, rest: Hsla, labels: Hsla) -> AnyElement {
    let max = hours.iter().copied().max().unwrap_or(0).max(1) as f32;
    let peak = hours.iter().position(|m| *m as f32 == max);
    let vals: Vec<f32> = hours.iter().map(|m| *m as f32 / max).collect();
    let ms = if motion::ui_motion() { motion::scaled(1200) } else { 1 };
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
pub fn glass() -> Div {
    div().rounded(rx(TILE_R)).bg(c(TEXT).opacity(0.06)).border_1().border_color(ca(SEP))
}

/// A dashboard tile: a shape badge, a title and a caption, then the body.
pub fn tile(badge: AnyElement, title: &str, sub: String, body: AnyElement) -> Div {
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
pub fn fan(covers: &[Option<String>], size: f32, id: (&'static str, u64)) -> AnyElement {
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
    pub fn pill(&mut self, key: &str, glyph: Option<IconName>, label: &str, on: bool, h: f32, cx: &mut Context<Self>) -> Stateful<Div> {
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
}
