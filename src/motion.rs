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
    static SPEED: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    static SHAPES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// The "Animation speed" setting: durations are divided by it.
pub fn set_speed(speed: f32) {
    SPEED.with(|s| s.set(speed.clamp(0.25, 4.0)));
}

pub fn speed() -> f32 {
    SPEED.with(|s| s.get())
}

/// `ms` at the animation speed (at least 1).
pub fn scaled(ms: u64) -> u64 {
    ((ms as f32 / speed()).round() as u64).max(1)
}

/// Shape badges turn and morph ("Moving shapes"), unless motion is off.
pub fn set_shapes(on: bool) {
    SHAPES.with(|s| s.set(on));
}

pub fn shapes_move() -> bool {
    SHAPES.with(|s| s.get()) && ui_motion()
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
    let ms = scaled(ms.min(200));
    // Every element animation runs at the "Animation frame rate" setting, not the display's.
    let fps = 1.0 / frame().as_secs_f32().max(1.0 / 480.0);
    let a = match style() {
        Style::Off => Animation::new(Duration::from_millis(1)),
        Style::Subtle => Animation::new(Duration::from_millis(ms * 3 / 4)).with_easing(ease),
        Style::Smooth => Animation::new(Duration::from_millis(ms)).with_easing(ease),
        Style::Snappy => Animation::new(Duration::from_millis(ms)).with_easing(ease_spring),
    };
    a.with_max_fps(fps)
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
    let (ms, delay_ms) = (scaled(ms), if delay_ms == 0 { 0 } else { scaled(delay_ms) });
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
        if f.from == f.to || !ui_motion() {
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


// ------------------------------------------------------------------ frame rate

thread_local! {
    static FRAME: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::from_micros(16_667)) };
    static PERF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pending frame request of each view and when it is due.
    static TICKS: std::cell::RefCell<HashMap<EntityId, Instant>> = std::cell::RefCell::new(Default::default());
}

/// The time between animation frames for `rate`. `display` is the monitor's
/// refresh interval when the platform reports it (Match display falls back to
/// 60 fps without it). Never faster than 240 fps.
pub fn frame_interval(rate: crate::model::FrameRate, display: Option<Duration>) -> Duration {
    use crate::model::FrameRate;
    let us = match rate {
        FrameRate::Fps30 => 33_333,
        FrameRate::Fps60 => 16_667,
        FrameRate::Fps120 => 8_333,
        FrameRate::Display => display
            .map(|d| d.as_micros() as u64)
            .filter(|us| *us > 0)
            .unwrap_or(16_667),
    };
    Duration::from_micros(us.clamp(4_167, 100_000))
}

/// Applies the frame-rate setting (call when prefs or the window's display
/// change). Every frame loop reads it through [`frame`].
pub fn set_frame_rate(rate: crate::model::FrameRate, display: Option<Duration>) {
    FRAME.with(|f| f.set(frame_interval(rate, display)));
}

/// The current animation frame interval.
pub fn frame() -> Duration {
    FRAME.with(|f| f.get())
}

/// Performance mode: hover / selection transitions are instant (Tauri `body.perf`).
pub fn set_perf(on: bool) {
    PERF.with(|p| p.set(on));
}

/// Whether small UI transitions (hover fades, pills, switches) run at all.
pub fn ui_motion() -> bool {
    style() != Style::Off && !PERF.with(|p| p.get())
}

/// A UI transition's length in the current style (0 when motion is off).
pub fn ui_ms(ms: u64) -> u64 {
    if !ui_motion() {
        return 0;
    }
    let ms = scaled(ms.min(200));
    if style() == Style::Subtle { ms * 3 / 4 } else { ms }
}

/// Tauri caps every drawing loop at 30 fps in performance mode and at 15 fps
/// while another window has focus (app.js:144-151 `FPS_UNFOCUSED`, `slotMs`).

/// The frame interval a drawing loop of `window` runs at: the "Animation
/// frame rate" setting, capped like Tauri's `slotMs` (app.js:149-151).
pub fn loop_interval(_window: &Window) -> Duration {
    // The "Animation frame rate" setting alone: the user watches noxx while another
    // app has focus, and performance mode turns effects off rather than slowing them.
    // A minimised or hidden window gets no frames at all.
    frame()
}

/// The clock frame slots are counted on (Tauri counts on `performance.now()`).
fn slot_epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// The start of the frame slot after the one `now` is in, for slots of
/// `interval` (app.js:157-159 `slot = floor(now / ms)`, next = `(slot+1)·ms`).
pub fn next_slot(now: Instant, interval: Duration) -> Instant {
    let epoch = slot_epoch();
    let ms = interval.as_nanos().max(1);
    let since = now.saturating_duration_since(epoch).as_nanos();
    let slot = since / ms;
    epoch + Duration::from_nanos(((slot + 1) * ms) as u64)
}

/// How early a display frame may land and still count for its slot: half a
/// millisecond, so a vsync that lands just before the boundary is not wasted
/// on a whole extra refresh (Tauri re-requests a frame in that case).
const SLOT_SLACK: Duration = Duration::from_micros(500);

/// Runs `f` on the first display frame at or after `at` (app.js:153-163
/// `nextFrame`): sleeps on a timer until 4 ms before, then waits for display
/// frames, so loops land on vsync at an even rate instead of drifting by the
/// render time. Nothing runs while the window gets no frames (minimised).
pub fn at_frame(window: &Window, cx: &mut App, at: Instant, f: impl FnOnce(&mut Window, &mut App) + 'static) {
    fn poll(window: &Window, at: Instant, f: Box<dyn FnOnce(&mut Window, &mut App)>) {
        window.on_next_frame(move |window, cx| {
            if Instant::now() + SLOT_SLACK >= at {
                f(window, cx)
            } else {
                poll(window, at, f)
            }
        });
    }
    let f: Box<dyn FnOnce(&mut Window, &mut App)> = Box::new(f);
    let wait = at.saturating_duration_since(Instant::now()).saturating_sub(Duration::from_millis(4));
    if wait.is_zero() {
        poll(window, at, f);
        return;
    }
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        let _ = handle.update(cx, |_, window, _| poll(window, at, f));
    })
    .detach();
}

/// Asks for one more frame of the view being drawn, on the next frame slot
/// of [`loop_interval`]: the driver for [`Glide`] / [`Tween`]. One pending
/// tick per view, so idle views cost nothing and many running animations
/// still repaint once per frame.
pub fn request_tick(window: &mut Window, cx: &mut App) {
    request_tick_in(frame(), window, cx);
}

/// [`request_tick`] for a slower animation: the next frame `dt` from now (never
/// sooner than [`frame`]). A sooner request for the same view still wins, so a
/// slow ambient loop never holds back a fast one; a later one rides along.
pub fn request_tick_in(dt: Duration, window: &mut Window, cx: &mut App) {
    let view = window.current_view();
    let dt = dt.max(frame());
    let due = Instant::now() + dt;
    let sooner = TICKS.with(|t| {
        let mut t = t.borrow_mut();
        match t.get(&view) {
            Some(pending) if *pending <= due => false,
            _ => {
                t.insert(view, due);
                true
            }
        }
    });
    if !sooner {
        return;
    }
    // Land on a vsync slot (W3) at least `dt` from now (W5's slower loops).
    let iv = loop_interval(window);
    let at = next_slot(Instant::now() + dt.saturating_sub(iv), iv);
    at_frame(window, cx, at, move |_, cx| {
        // A sooner request replaced this one and has already drawn the frame.
        let mine = TICKS.with(|t| {
            let mut t = t.borrow_mut();
            if t.get(&view) == Some(&due) {
                t.remove(&view);
                true
            } else {
                false
            }
        });
        if mine {
            cx.notify(view);
        }
    });
}

/// The frame interval for slow continuous motion that moves at most `px_per_s`:
/// about half a pixel per frame, between [`frame`] and 10 fps.
pub fn ambient_interval(px_per_s: f32) -> Duration {
    let ms = if px_per_s > 0.0 { 500.0 / px_per_s } else { 100.0 };
    Duration::from_secs_f32((ms / 1000.0).clamp(frame().as_secs_f32(), 0.1))
}

// ------------------------------------------------------------------ tweens

/// A retargetable scalar transition (the switch knob, a pill's opacity).
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    ms: u64,
}

impl Tween {
    pub fn settled(v: f32) -> Self {
        Tween { from: v, to: v, start: Instant::now(), ms: 0 }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// The value at `now` and whether it is still moving.
    pub fn at(&self, now: Instant) -> (f32, bool) {
        let el = now.saturating_duration_since(self.start).as_millis() as u64;
        if self.ms == 0 || el >= self.ms || self.from == self.to {
            return (self.to, false);
        }
        (lerp(self.from, self.to, ease(el as f32 / self.ms as f32)), true)
    }

    /// Heads to `to` over `ms` from wherever it is now.
    pub fn retarget(&mut self, to: f32, ms: u64, now: Instant) {
        if to == self.to {
            return;
        }
        let (cur, _) = self.at(now);
        *self = Tween { from: cur, to, start: now, ms };
    }
}

/// A rectangle in pixels relative to some container (x, y, w, h).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
        Rect { x: lerp(a.x, b.x, t), y: lerp(a.y, b.y, t), w: lerp(a.w, b.w, t), h: lerp(a.h, b.h, t) }
    }

    /// The smallest rectangle holding both.
    pub fn union(a: Rect, b: Rect) -> Rect {
        let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
        let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }
}

/// How a [`Glide`] moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// Straight to the target on the noxx curve (segmented thumbs, chips).
    Slide,
}

/// A retargetable rectangle transition: a sliding selection pill.
#[derive(Clone, Copy, Debug)]
pub struct Glide {
    from: Rect,
    to: Rect,
    start: Instant,
    ms: u64,
    path: Path,
}

impl Glide {
    pub fn settled(r: Rect) -> Self {
        Glide { from: r, to: r, start: Instant::now(), ms: 0, path: Path::Slide }
    }

    /// The rectangle `el_ms` into the transition and whether it still moves.
    pub fn sample(&self, el_ms: f32) -> (Rect, bool) {
        if self.ms == 0 || el_ms >= self.ms as f32 || self.from == self.to {
            return (self.to, false);
        }
        let p = (el_ms / self.ms as f32).clamp(0.0, 1.0);
        let r = match self.path {
            Path::Slide => Rect::lerp(self.from, self.to, ease(p)),
        };
        (r, true)
    }

    pub fn at(&self, now: Instant) -> (Rect, bool) {
        self.sample(now.saturating_duration_since(self.start).as_secs_f32() * 1000.0)
    }

    pub fn running(&self, now: Instant) -> bool {
        self.at(now).1
    }

    /// Heads to `to` from wherever it is now.
    pub fn retarget(&mut self, to: Rect, ms: u64, path: Path, now: Instant) {
        let (cur, _) = self.at(now);
        *self = Glide { from: cur, to, start: now, ms, path };
    }

    /// The same item moved (layout, resize): follow it without a new transition.
    pub fn track(&mut self, to: Rect, now: Instant) {
        if self.running(now) {
            self.to = to;
        } else {
            *self = Glide::settled(to);
        }
    }
}

/// One sliding pill's memory: which item it sits on, its glide and fade.
pub struct PillSlot {
    key: Option<SharedString>,
    glide: Glide,
    alpha: Tween,
}

impl Default for PillSlot {
    fn default() -> Self {
        PillSlot { key: None, glide: Glide::settled(Rect::default()), alpha: Tween::settled(0.0) }
    }
}

pub type Pill = std::rc::Rc<std::cell::RefCell<PillSlot>>;

/// Pill slots by group key (owned by the view).
///
/// A slot holds one glide measured against one container, so it must be
/// driven by exactly one pill per frame. Two groups that asked for the same
/// key (the side bar's "rail" and the Settings "Side bar" segmented control
/// once did) would share it: each canvas re-targeted the glide to its own
/// items and painted the other's rectangle at its own origin, so the side bar
/// showed the segment's thumb at its top-left, above Home. Every claim is
/// therefore unique within a frame: a second claim of a key gets its own slot.
#[derive(Default)]
pub struct Pills {
    map: HashMap<SharedString, Pill>,
    claimed: std::collections::HashSet<SharedString>,
}

impl Pills {
    /// Call once at the start of each render.
    pub fn new_frame(&mut self) {
        self.claimed.clear();
    }

    /// The slot for `group` and the key it was filed under (use that key for
    /// the items' probes too). A key already claimed this frame gets a
    /// distinct, stable slot (`group#2`, `group#3`… in claim order).
    pub fn claim(&mut self, group: &str) -> (SharedString, Pill) {
        let mut key = SharedString::from(group.to_string());
        let mut n = 1;
        while self.claimed.contains(&key) {
            n += 1;
            key = SharedString::from(format!("{group}#{n}"));
        }
        if n > 1 {
            log::warn!("pill group {group:?} claimed {n} times in one frame");
        }
        self.claimed.insert(key.clone());
        let pill = self.map.entry(key.clone()).or_default().clone();
        (key, pill)
    }
}

/// A selection pill that slides between the items of a group (the noxx
/// switcher / Tauri sidebar indicator). Put it as an early child of the
/// group's `relative()` container, under the items; each item records its
/// bounds with `widgets::probe` into its cell, and the selected one's cell is
/// passed here as `sel` with its key. It paints in the same frame the items
/// are laid out, so it never lags behind layout, and asks for frames (at the
/// frame-rate setting) only while moving.
pub fn pill(
    slot: Pill,
    sel: Option<(SharedString, std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>)>,
    color: Hsla,
    radius: Pixels,
    path: Path,
    ms: u64,
) -> AnyElement {
    let sel2 = sel.clone();
    canvas(
        move |_, _, _| {
            // Items lay out after this: a cell still empty at paint time means
            // the selected item is not on screen.
            if let Some((_, cell)) = &sel2 {
                cell.set(Bounds::default());
            }
        },
        move |b, _, window, cx| {
            let now = Instant::now();
            let mut s = slot.borrow_mut();
            let target = sel.as_ref().and_then(|(k, cell)| {
                let c = cell.get();
                (f32::from(c.size.width) > 0.0).then(|| {
                    (
                        k.clone(),
                        Rect {
                            x: f32::from(c.origin.x - b.origin.x),
                            y: f32::from(c.origin.y - b.origin.y),
                            w: f32::from(c.size.width),
                            h: f32::from(c.size.height),
                        },
                    )
                })
            });
            match target {
                Some((k, r)) => {
                    let shown = s.alpha.target() > 0.0 && s.key.is_some();
                    if !shown {
                        s.glide = Glide::settled(r);
                    } else if s.key.as_ref() != Some(&k) {
                        s.glide.retarget(r, ui_ms(ms), path, now);
                    } else {
                        s.glide.track(r, now);
                    }
                    s.key = Some(k);
                    s.alpha.retarget(1.0, ui_ms(150), now);
                }
                None => {
                    s.key = None;
                    s.alpha.retarget(0.0, ui_ms(150), now);
                }
            }
            let (r, moving) = s.glide.at(now);
            let (a, fading) = s.alpha.at(now);
            if a > 0.0 && r.w > 0.0 {
                let o = b.origin;
                let rb = Bounds::new(
                    point(o.x + gpui_kit::px(r.x), o.y + gpui_kit::px(r.y)),
                    size(gpui_kit::px(r.w), gpui_kit::px(r.h)),
                );
                let rad = radius.min(gpui_kit::px(r.w.min(r.h) / 2.0));
                window.paint_quad(fill(rb, color.opacity(color.a * a)).corner_radii(rad));
            }
            if moving || fading {
                request_tick(window, cx);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// Scalar tweens by key (switch knobs), shared with paint closures.
#[derive(Default)]
pub struct Tweens {
    map: HashMap<SharedString, std::rc::Rc<std::cell::Cell<Option<Tween>>>>,
}

impl Tweens {
    pub fn get(&mut self, key: &str) -> std::rc::Rc<std::cell::Cell<Option<Tween>>> {
        self.map.entry(SharedString::from(key.to_string())).or_default().clone()
    }
}

/// Samples a tween cell toward `target` (first use adopts it), asking for a
/// frame while it moves. For paint closures.
pub fn drive(cell: &std::rc::Rc<std::cell::Cell<Option<Tween>>>, target: f32, ms: u64, window: &mut Window, cx: &mut App) -> f32 {
    let now = Instant::now();
    let mut tw = cell.get().unwrap_or_else(|| Tween::settled(target));
    tw.retarget(target, ui_ms(ms), now);
    cell.set(Some(tw));
    let (v, moving) = tw.at(now);
    if moving {
        request_tick(window, cx);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::{Glide, Path, Rect, Tween, ease, frame_interval, next_slot};
    use std::time::{Duration, Instant};
    use crate::model::FrameRate;

    #[test]
    fn frames_land_on_even_slots() {
        // Tauri nextFrame: the next slot boundary, never the current one, and
        // successive slots are exactly one interval apart however late a frame ran.
        let ms = Duration::from_micros(33_333);
        next_slot(Instant::now(), ms); // starts the slot clock
        let now = Instant::now();
        let a = next_slot(now, ms);
        assert!(a > now && a - now <= ms);
        let b = next_slot(a + Duration::from_millis(9), ms);
        assert_eq!(b - a, ms);
        let c = next_slot(b + Duration::from_millis(1), ms);
        assert_eq!(c - b, ms);
    }

    #[test]
    fn pill_groups_never_share_a_slot_in_one_frame() {
        let mut p = super::Pills::default();
        p.new_frame();
        let (ka, a) = p.claim("rail");
        let (kb, b) = p.claim("rail");
        assert_eq!(ka.as_ref(), "rail");
        assert_eq!(kb.as_ref(), "rail#2");
        assert!(!std::rc::Rc::ptr_eq(&a, &b));
        // Next frame: the same claims land on the same slots again.
        p.new_frame();
        let (ka2, a2) = p.claim("rail");
        let (kb2, b2) = p.claim("rail");
        assert_eq!((ka2, kb2), (ka, kb));
        assert!(std::rc::Rc::ptr_eq(&a, &a2) && std::rc::Rc::ptr_eq(&b, &b2));
    }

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

    #[test]
    fn frame_rate_maps_to_intervals() {
        assert_eq!(frame_interval(FrameRate::Fps30, None), Duration::from_micros(33_333));
        assert_eq!(frame_interval(FrameRate::Fps60, Some(Duration::from_millis(7))), Duration::from_micros(16_667));
        assert_eq!(frame_interval(FrameRate::Fps120, None), Duration::from_micros(8_333));
        // Match display follows the monitor, 60 fps when it is unknown.
        assert_eq!(frame_interval(FrameRate::Display, Some(Duration::from_micros(6_944))), Duration::from_micros(6_944));
        assert_eq!(frame_interval(FrameRate::Display, None), Duration::from_micros(16_667));
        assert_eq!(frame_interval(FrameRate::Display, Some(Duration::ZERO)), Duration::from_micros(16_667));
    }

    #[test]
    fn tween_retargets_from_where_it_is() {
        let t0 = Instant::now();
        let mut t = Tween::settled(0.0);
        assert_eq!(t.at(t0), (0.0, false));
        t.retarget(1.0, 160, t0);
        let (mid, moving) = t.at(t0 + Duration::from_millis(40));
        assert!(moving && mid > 0.0 && mid < 1.0);
        t.retarget(0.0, 160, t0 + Duration::from_millis(40));
        let (v, _) = t.at(t0 + Duration::from_millis(40));
        assert!((v - mid).abs() < 1e-4, "no jump on retarget");
        assert_eq!(t.at(t0 + Duration::from_millis(400)), (0.0, false));
        // Zero length (motion off) lands at once.
        t.retarget(1.0, 0, t0);
        assert_eq!(t.at(t0), (1.0, false));
    }

    #[test]
    fn glide_slides_and_stretches_within_its_time() {
        let a = Rect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 };
        let b = Rect { x: 0.0, y: 200.0, w: 100.0, h: 40.0 };
        let t0 = Instant::now();
        let mut g = Glide::settled(a);
        g.retarget(b, 200, Path::Slide, t0);
        assert_eq!(g.sample(0.0).0, a);
        let (m, moving) = g.sample(100.0);
        assert!(moving && m.y > 100.0 && m.y < 200.0 && m.h == 40.0);
        assert_eq!(g.sample(200.0), (b, false));
    }

    #[test]
    fn glide_track_follows_layout_without_animating() {
        let a = Rect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 };
        let moved = Rect { x: 10.0, ..a };
        let now = Instant::now();
        let mut g = Glide::settled(a);
        g.track(moved, now);
        assert_eq!(g.at(now), (moved, false));
    }

    #[test]
    fn rect_union_covers_both() {
        let u = Rect::union(Rect { x: 10.0, y: 5.0, w: 10.0, h: 10.0 }, Rect { x: 0.0, y: 30.0, w: 5.0, h: 5.0 });
        assert_eq!(u, Rect { x: 0.0, y: 5.0, w: 20.0, h: 30.0 });
    }
}
