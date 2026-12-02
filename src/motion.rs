#![allow(dead_code)]
//! noxx's motion: one curve, short durations (nothing over 200 ms), and a
//! fade tracker so fills cross-fade instead of snapping.
//!
//! Every animation goes through GPUI's `with_animation`, which honours
//! `App::reduce_motion` (set from the user's setting) by drawing the end state.

#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Colour changes (hover, selection).
pub const COLOR_MS: u64 = 120;
/// Opacity / position changes (detail panel swap, toasts).
pub const FADE_MS: u64 = 160;
/// Context menus and dropdowns.
pub const MENU_MS: u64 = 140;
/// Modals.
pub const MODAL_MS: u64 = 160;
/// Page switch.
pub const PAGE_MS: u64 = 110;
/// List cascade: rows start this far apart…
pub const CASCADE_STEP_MS: u64 = 20;
/// …each fades this long, and the last starts early enough that the whole
/// cascade ends by 200 ms.
pub const CASCADE_ROW_MS: u64 = 120;

/// CSS `cubic-bezier(.2, .8, .2, 1)`.
pub fn ease(t: f32) -> f32 {
    cubic_bezier(0.2, 0.8, 0.2, 1.0, t)
}

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let bez = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let dbez = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * a + 6.0 * u * s * (b - a) + 3.0 * s * s * (1.0 - b)
    };
    // Solve x(s) = t (Newton, then bisection as a fallback).
    let mut s = t;
    for _ in 0..8 {
        let x = bez(x1, x2, s) - t;
        let d = dbez(x1, x2, s);
        if x.abs() < 1e-5 {
            return bez(y1, y2, s);
        }
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - x / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    s = t;
    for _ in 0..24 {
        let x = bez(x1, x2, s);
        if (x - t).abs() < 1e-5 {
            break;
        }
        if x < t {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.0;
    }
    bez(y1, y2, s)
}

/// Emphasized deceleration (Material's emphasized-decel).
pub fn ease_emphasized(t: f32) -> f32 {
    cubic_bezier(0.05, 0.7, 0.1, 1.0, t)
}

/// A short overshoot ("spring-like", back-out), for the Snappy style.
pub fn ease_spring(t: f32) -> f32 {
    let c1 = 1.3;
    let c3 = c1 + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Off,
    Subtle,
    Smooth,
    Snappy,
}

thread_local! {
    static STYLE: std::cell::Cell<Style> = const { std::cell::Cell::new(Style::Smooth) };
}

pub fn set_style(key: &str) {
    STYLE.with(|s| {
        s.set(match key {
            "off" => Style::Off,
            "subtle" => Style::Subtle,
            "snappy" => Style::Snappy,
            _ => Style::Smooth,
        })
    });
}

pub fn style() -> Style {
    STYLE.with(|s| s.get())
}

/// A transition of `ms` (≤200) in the current animation style.
pub fn anim(ms: u64) -> Animation {
    let ms = ms.min(200);
    match style() {
        Style::Off => Animation::new(Duration::from_millis(1)),
        Style::Subtle => Animation::new(Duration::from_millis(ms * 3 / 4)).with_easing(ease),
        Style::Smooth => Animation::new(Duration::from_millis(ms)).with_easing(ease),
        Style::Snappy => Animation::new(Duration::from_millis(ms)).with_easing(ease_spring),
    }
}

/// The rail sliding open or shut (width and the gap beside it).
pub const RAIL_MS: u64 = 160;
/// Rail labels fading out before the rail finishes closing…
pub const RAIL_LABEL_MS: u64 = 90;
/// …and fading back in once it is mostly open (delay + fade ≤ 200 ms).
pub const RAIL_LABEL_DELAY_MS: u64 = 70;

/// A retargetable value transition of `ms` (≤200) in the current style, for
/// `base::TransitionState`: interrupted mid-way it carries on from where the
/// value is. Off and reduce motion finish at once; it only requests frames
/// while running.
pub fn transition(ms: u64) -> base::Transition {
    transition_after(0, ms)
}

/// [`transition`] that holds its start value for `delay_ms` first. Delay and
/// duration together stay within 200 ms.
pub fn transition_after(delay_ms: u64, ms: u64) -> base::Transition {
    let ms = ms.min(200);
    let delay_ms = delay_ms.min(200 - ms);
    let t = |d: u64, ms: u64| {
        base::Transition::new(Duration::from_millis(ms)).delay(Duration::from_millis(d))
    };
    match style() {
        Style::Off => base::Transition::new(Duration::ZERO),
        Style::Subtle => t(delay_ms * 3 / 4, ms * 3 / 4).ease(ease),
        Style::Smooth => t(delay_ms, ms).ease(ease),
        Style::Snappy => t(delay_ms, ms).ease(ease_spring),
    }
}

/// A transition that adopts its target at once (for direct manipulation).
pub fn instant() -> base::Transition {
    base::Transition::new(Duration::ZERO)
}

/// Whether a sampled transition still needs frames.
pub fn running(s: base::MotionStatus) -> bool {
    matches!(s, base::MotionStatus::Running | base::MotionStatus::Delayed)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Stagger delay for item `i` so a cascade of `item_ms` rows ends by 200 ms.
pub fn stagger_delay(i: usize, item_ms: u64) -> u64 {
    let budget = 200u64.saturating_sub(item_ms);
    (i as u64 * CASCADE_STEP_MS).min(budget)
}

/// A short horizontal shake offset (error feedback, ≤180 ms).
pub fn shake(t: f32, amp: f32) -> f32 {
    amp * (1.0 - t) * (t * 18.0).sin()
}

/// A pause that holds the start state (for cascades).
pub fn hold(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms.max(1)))
}

pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let l = |x: f32, y: f32| x + (y - x) * t;
    Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    }
    .into()
}

#[derive(Clone, Copy)]
struct Fade {
    from: Hsla,
    to: Hsla,
    epoch: u32,
    since: Instant,
}

/// Remembers each element's last fill so a change can animate from it.
#[derive(Default)]
pub struct Fades {
    map: HashMap<SharedString, Fade>,
}

impl Fades {
    /// The fill for `key` heading to `target`: an absolutely positioned layer
    /// to put first in a `relative()` element.
    pub fn layer(&mut self, key: &str, target: Hsla, radius: f32) -> AnyElement {
        let key: SharedString = SharedString::from(key.to_string());
        let f = match self.map.get_mut(&key) {
            Some(f) if f.to == target => {
                // A settled fade stays settled: an element that unmounts and
                // comes back (the rail's handle) must not replay it.
                if f.from != f.to && f.since.elapsed() >= Duration::from_millis(200) {
                    f.from = f.to;
                }
                *f
            }
            Some(f) => {
                f.from = f.to;
                f.to = target;
                f.epoch = f.epoch.wrapping_add(1);
                f.since = Instant::now();
                *f
            }
            None => {
                let f = Fade {
                    from: target,
                    to: target,
                    epoch: 0,
                    since: Instant::now(),
                };
                self.map.insert(key.clone(), f);
                f
            }
        };
        let base = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(rx(radius));
        if f.from == f.to {
            return base.bg(f.to).into_any_element();
        }
        let (from, to) = (f.from, f.to);
        base.with_animation(
            SharedString::from(format!("{key}~{}", f.epoch)),
            anim(COLOR_MS),
            move |d, t| d.bg(mix(from, to, t)),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::ease;

    #[test]
    fn curve_is_monotone_and_ends_right() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        let mut prev = 0.0;
        for i in 1..=100 {
            let v = ease(i as f32 / 100.0);
            assert!(v >= prev - 1e-4, "not monotone at {i}");
            prev = v;
        }
        // Fast start: by a quarter of the time most of the way is done.
        assert!(ease(0.25) > 0.6);
    }
}
